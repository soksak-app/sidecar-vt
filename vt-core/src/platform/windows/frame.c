// The native frame of Windows (vt-core/src/frame.h). It draws the screen with GDI into a section backed by the paging
// file that the frame creates with CreateFileMappingW, without a name, of width x 4 x height bytes rounded up to the page
// size, the size that the system gives a section of the paging file and that the host checks (core
// docs/spec/native-surfaces.md#image-frames-on-windows); the frame and the host use its first width x 4 x height bytes. CreateDIBSection maps that section as a top-down 32-bit DIB, so
// its rows are width x 4 bytes, top row first, without padding, in the byte order B, G, R, X. GDI leaves the fourth byte
// of the pixels that it draws undefined, so the draw sets it to 255 at its end: every pixel of a frame is opaque, and an
// opaque premultiplied bgra8 pixel equals its straight value. Uniscribe shapes the text of each cell and chooses the
// fallback font of a character that the terminal font lacks (ScriptStringAnalyse with SSA_FALLBACK), and the Windows
// Imaging Component decodes the inline images. Every rectangle that the draw computes is in the coordinates of the macOS
// frame, with the origin at the bottom left, so the frames of all platforms report the same render metadata
// (vt-core/src/frame.rs); rect_pixels converts a rectangle to the top-left pixels of GDI.

#define COBJMACROS
#define NOMINMAX

#pragma warning(push, 3)
#include <windows.h>
#include <objbase.h>
#include <initguid.h>
#include <wincodec.h>
#include <usp10.h>
#pragma warning(pop)

#include "frame.h"

#include <limits.h>
#include <math.h>
#include <stdbool.h>
#include <stdlib.h>
#include <wchar.h>

// The interface identifier of IWICImagingFactory (MIDL_INTERFACE "ec5ec8a9-c395-4314-9c77-54d7a935ff70" of
// wincodec.h), which the SDK declares without a definition in a header.
static const IID FRAME_IID_IWICImagingFactory = {
    0xec5ec8a9, 0xc395, 0x4314, {0x9c, 0x77, 0x54, 0xd7, 0xa9, 0x35, 0xff, 0x70}};

// The font owns the face name that GDI selects and the family name in UTF-8.
struct FrameFont {
    WCHAR face[LF_FACESIZE];
    char *family;
};

// A top-down 32-bit DIB and its pixels.
typedef struct {
    HBITMAP bitmap;
    uint8_t *pixels;
} Surface;

struct Frame {
    // The section backed by the paging file and the DIB over it, which the draw writes and the host copies.
    HANDLE section;
    Surface target;
    uint32_t width;
    uint32_t height;
    // The strips of a strip frame: a DIB of the frame size that holds row r at the rows of row r, and the overlay into
    // which the draw composites the inline images over a copy of the strip pixels under them. No bitmap for a full frame.
    Surface strips;
    Surface overlay;
    // The serialized cells of each row as its strip was drawn, and the configuration the strips were drawn with.
    uint8_t **rows;
    size_t *row_lengths;
    uint32_t row_count;
    uint8_t *configuration;
    size_t configuration_length;
    uint32_t strips_drawn;
};

// A growable byte buffer for the serialized rows, the configuration and the rectangles of a composition.
typedef struct {
    uint8_t *bytes;
    size_t length;
    size_t capacity;
    bool failed;
} Buffer;

static void buffer_append(Buffer *buffer, const void *bytes, size_t length) {
    if (buffer->failed) return;
    if (buffer->length + length > buffer->capacity) {
        size_t capacity = buffer->capacity ? buffer->capacity : 64;
        while (capacity < buffer->length + length) capacity *= 2;
        uint8_t *grown = realloc(buffer->bytes, capacity);
        if (!grown) {
            buffer->failed = true;
            return;
        }
        buffer->bytes = grown;
        buffer->capacity = capacity;
    }
    memcpy(buffer->bytes + buffer->length, bytes, length);
    buffer->length += length;
}

static void buffer_free(Buffer *buffer) {
    free(buffer->bytes);
    buffer->bytes = NULL;
    buffer->length = buffer->capacity = 0;
}

// A rectangle of rows y and columns x in the coordinates of the frame with the origin at the bottom left.
typedef struct {
    double x;
    double y;
    double width;
    double height;
} VtFrameRect;

static VtFrameRect rect_make(double x, double y, double width, double height) {
    VtFrameRect rect;
    rect.x = x;
    rect.y = y;
    rect.width = width;
    rect.height = height;
    return rect;
}

// The pixels of a rectangle given in the bottom-left coordinates of the draw: those whose centres it contains, on its
// left and top edges but not on its right and bottom edges, clamped to the frame.
static RECT rect_pixels(const Frame *frame, VtFrameRect rect) {
    double top = (double)frame->height - rect.y - rect.height;
    RECT pixels;
    pixels.left = (LONG)fmin(fmax(ceil(rect.x - 0.5), 0.0), (double)frame->width);
    pixels.top = (LONG)fmin(fmax(ceil(top - 0.5), 0.0), (double)frame->height);
    pixels.right = (LONG)fmin(fmax(ceil(rect.x + rect.width - 0.5), 0.0), (double)frame->width);
    pixels.bottom = (LONG)fmin(fmax(ceil(top + rect.height - 0.5), 0.0), (double)frame->height);
    return pixels;
}

static RECT rect_intersect(RECT a, RECT b) {
    RECT result;
    result.left = a.left > b.left ? a.left : b.left;
    result.top = a.top > b.top ? a.top : b.top;
    result.right = a.right < b.right ? a.right : b.right;
    result.bottom = a.bottom < b.bottom ? a.bottom : b.bottom;
    return result;
}

static RECT frame_box(const Frame *frame) {
    RECT box;
    box.left = 0;
    box.top = 0;
    box.right = (LONG)frame->width;
    box.bottom = (LONG)frame->height;
    return box;
}

// Fills the pixels of rect within clip with a color, or with one minus each pixel for a difference fill, as the
// difference with white gives. It writes the pixels directly, after GDI finished the drawing that it batched.
static void pixels_fill(const Frame *frame, uint8_t *pixels, VtFrameRect rect, RECT clip, const uint8_t rgb[3],
                        bool difference) {
    RECT area = rect_intersect(rect_pixels(frame, rect), clip);
    if (area.right <= area.left || area.bottom <= area.top) return;
    GdiFlush();
    size_t bytes_per_row = (size_t)frame->width * 4;
    for (LONG y = area.top; y < area.bottom; y++) {
        uint8_t *row = pixels + (size_t)y * bytes_per_row;
        for (LONG x = area.left; x < area.right; x++) {
            uint8_t *pixel = row + (size_t)x * 4;
            if (difference) {
                pixel[0] = (uint8_t)(255 - pixel[0]);
                pixel[1] = (uint8_t)(255 - pixel[1]);
                pixel[2] = (uint8_t)(255 - pixel[2]);
            } else {
                pixel[0] = rgb[2];
                pixel[1] = rgb[1];
                pixel[2] = rgb[0];
            }
            pixel[3] = 255;
        }
    }
}

// Makes the pixels of the rows from top to bottom opaque, after GDI finished its drawing.
static void pixels_opaque(const Frame *frame, uint8_t *pixels, uint32_t top, uint32_t bottom) {
    GdiFlush();
    size_t bytes_per_row = (size_t)frame->width * 4;
    for (uint32_t y = top; y < bottom && y < frame->height; y++) {
        uint8_t *row = pixels + (size_t)y * bytes_per_row;
        for (uint32_t x = 0; x < frame->width; x++) row[(size_t)x * 4 + 3] = 255;
    }
}

// Creates a top-down 32-bit DIB of the given size over the section, or over memory of its own when section is NULL.
static bool surface_create(Surface *surface, uint32_t width, uint32_t height, HANDLE section) {
    BITMAPINFO info;
    memset(&info, 0, sizeof(info));
    info.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    info.bmiHeader.biWidth = (LONG)width;
    // A negative height makes the DIB top-down: its first row is the top row.
    info.bmiHeader.biHeight = -(LONG)height;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    void *bits = NULL;
    HBITMAP bitmap = CreateDIBSection(NULL, &info, DIB_RGB_COLORS, &bits, section, 0);
    if (!bitmap) return false;
    if (!bits) {
        DeleteObject(bitmap);
        return false;
    }
    surface->bitmap = bitmap;
    surface->pixels = bits;
    return true;
}

static void surface_destroy(Surface *surface) {
    if (surface->bitmap) DeleteObject(surface->bitmap);
    surface->bitmap = NULL;
    surface->pixels = NULL;
}

// A memory device context with a surface and a font selected into it, for the time of one draw.
typedef struct {
    HDC dc;
    HGDIOBJ previous_bitmap;
    HGDIOBJ previous_font;
} Painter;

static bool selected(HGDIOBJ previous) {
    return previous != NULL && previous != HGDI_ERROR;
}

static void painter_end(Painter *painter) {
    if (!painter->dc) return;
    GdiFlush();
    if (selected(painter->previous_font)) SelectObject(painter->dc, painter->previous_font);
    if (selected(painter->previous_bitmap)) SelectObject(painter->dc, painter->previous_bitmap);
    DeleteDC(painter->dc);
    painter->dc = NULL;
}

static bool painter_begin(Painter *painter, HBITMAP bitmap, HFONT font) {
    painter->previous_bitmap = NULL;
    painter->previous_font = NULL;
    painter->dc = CreateCompatibleDC(NULL);
    if (!painter->dc) return false;
    painter->previous_bitmap = SelectObject(painter->dc, bitmap);
    if (!selected(painter->previous_bitmap)) {
        painter_end(painter);
        return false;
    }
    if (font) {
        painter->previous_font = SelectObject(painter->dc, font);
        if (!selected(painter->previous_font)) {
            painter_end(painter);
            return false;
        }
    }
    SetBkMode(painter->dc, TRANSPARENT);
    SetTextAlign(painter->dc, TA_TOP | TA_LEFT | TA_NOUPDATECP);
    return true;
}

// Creates the frame memory of a frame of the given size: the section backed by the paging file and the DIB over it.
// Returns false on failure, with nothing left open.
static bool frame_target_create(Frame *frame) {
    SYSTEM_INFO system;
    GetSystemInfo(&system);
    uint64_t page = system.dwPageSize;
    uint64_t size = ((uint64_t)frame->width * 4 * frame->height + page - 1) / page * page;
    HANDLE section = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, (DWORD)(size >> 32),
                                        (DWORD)(size & 0xffffffffu), NULL);
    if (!section) return false;
    if (!surface_create(&frame->target, frame->width, frame->height, section)) {
        CloseHandle(section);
        return false;
    }
    frame->section = section;
    return true;
}

static Frame *frame_create(uint32_t width_px, uint32_t height_px) {
    // The host checks a width and height from 1 to 32767 (core docs/spec/native-surfaces.md#image-frames-on-windows).
    if (width_px == 0 || height_px == 0 || width_px > 32767 || height_px > 32767) return NULL;
    Frame *frame = calloc(1, sizeof(Frame));
    if (!frame) return NULL;
    frame->width = width_px;
    frame->height = height_px;
    if (!frame_target_create(frame)) {
        free(frame);
        return NULL;
    }
    return frame;
}

Frame *frame_new(uint32_t width_px, uint32_t height_px) {
    return frame_create(width_px, height_px);
}

Frame *frame_new_strip(uint32_t width_px, uint32_t height_px) {
    Frame *frame = frame_create(width_px, height_px);
    if (!frame) return NULL;
    if (!surface_create(&frame->strips, width_px, height_px, NULL) ||
        !surface_create(&frame->overlay, width_px, height_px, NULL)) {
        frame_drop(frame);
        return NULL;
    }
    return frame;
}

void *frame_section(Frame *frame) {
    return frame ? frame->section : NULL;
}

#ifdef SOKSAK_DIAGNOSTICS
uint32_t frame_strips_drawn(Frame *frame) {
    return frame->strips_drawn;
}
#endif

// A decoded inline image: premultiplied B, G, R, A rows, top row first, without padding.
typedef struct {
    uint32_t width;
    uint32_t height;
    uint8_t *pixels;
} Picture;

static void picture_free(Picture *picture) {
    free(picture->pixels);
    picture->pixels = NULL;
}

// Decodes the first frame of the data with the Windows Imaging Component into premultiplied BGRA. Returns false when the
// data is missing or does not decode. The call initializes COM on its thread for the time of the decode, unless the
// thread already holds a single-threaded apartment, in which the decoder also runs.
static bool picture_decode(const uint8_t *data, size_t length, Picture *picture) {
    if (!data || length == 0 || length > MAXDWORD) return false;
    HRESULT initialized = CoInitializeEx(NULL, COINIT_MULTITHREADED);
    if (FAILED(initialized) && initialized != RPC_E_CHANGED_MODE) return false;
    IWICImagingFactory *factory = NULL;
    IWICStream *stream = NULL;
    IWICBitmapDecoder *decoder = NULL;
    IWICBitmapFrameDecode *source = NULL;
    IWICFormatConverter *converter = NULL;
    bool decoded = false;
    HRESULT result = CoCreateInstance(&CLSID_WICImagingFactory1, NULL, CLSCTX_INPROC_SERVER,
                                      &FRAME_IID_IWICImagingFactory, (void **)&factory);
    if (SUCCEEDED(result)) result = IWICImagingFactory_CreateStream(factory, &stream);
    if (SUCCEEDED(result)) result = IWICStream_InitializeFromMemory(stream, (BYTE *)data, (DWORD)length);
    if (SUCCEEDED(result)) {
        result = IWICImagingFactory_CreateDecoderFromStream(factory, (IStream *)stream, NULL,
                                                            WICDecodeMetadataCacheOnDemand, &decoder);
    }
    if (SUCCEEDED(result)) result = IWICBitmapDecoder_GetFrame(decoder, 0, &source);
    if (SUCCEEDED(result)) result = IWICImagingFactory_CreateFormatConverter(factory, &converter);
    if (SUCCEEDED(result)) {
        result = IWICFormatConverter_Initialize(converter, (IWICBitmapSource *)source, &GUID_WICPixelFormat32bppPBGRA,
                                                WICBitmapDitherTypeNone, NULL, 0.0, WICBitmapPaletteTypeCustom);
    }
    UINT width = 0;
    UINT height = 0;
    if (SUCCEEDED(result)) result = IWICFormatConverter_GetSize(converter, &width, &height);
    // A DIB of 32767 x 32767 pixels is the largest that the draw paints, as a cairo image surface is on Linux.
    if (SUCCEEDED(result) && width > 0 && height > 0 && width <= 32767 && height <= 32767) {
        size_t size = (size_t)width * 4 * height;
        uint8_t *pixels = malloc(size);
        if (pixels && SUCCEEDED(IWICFormatConverter_CopyPixels(converter, NULL, width * 4, (UINT)size, pixels))) {
            picture->width = width;
            picture->height = height;
            picture->pixels = pixels;
            decoded = true;
        } else {
            free(pixels);
        }
    }
    if (converter) IWICFormatConverter_Release(converter);
    if (source) IWICBitmapFrameDecode_Release(source);
    if (decoder) IWICBitmapDecoder_Release(decoder);
    if (stream) IWICStream_Release(stream);
    if (factory) IWICImagingFactory_Release(factory);
    if (SUCCEEDED(initialized)) CoUninitialize();
    return decoded;
}

// The size at which a frame draws an image. False when the image has no area at that size.
static bool inline_image_drawn_size(const Picture *picture, uint32_t requested_width, uint32_t requested_height,
                                    uint8_t preserve_aspect_ratio, double *drawn_width, double *drawn_height) {
    double natural_width = picture->width;
    double natural_height = picture->height;
    double width = requested_width ? requested_width : natural_width;
    double height = requested_height ? requested_height : natural_height;
    if (preserve_aspect_ratio) {
        if (requested_width && !requested_height) {
            height = width * natural_height / natural_width;
        } else if (!requested_width && requested_height) {
            width = height * natural_width / natural_height;
        }
    }
    *drawn_width = width;
    *drawn_height = height;
    return width > 0 && height > 0;
}

int frame_inline_image_drawn_height(const uint8_t *data, size_t length, uint32_t width, uint32_t height,
                                    uint8_t preserve_aspect_ratio, uint32_t *drawn_height) {
    Picture picture = {0};
    if (!picture_decode(data, length, &picture)) return 0;
    double size[2] = {0, 0};
    bool drawable = inline_image_drawn_size(&picture, width, height, preserve_aspect_ratio, &size[0], &size[1]);
    picture_free(&picture);
    if (!drawable) return 0;
    *drawn_height = (uint32_t)ceil(size[1]);
    return 1;
}

// An image whose origin is past the frame has no pixel to draw. Both draws skip it.
static bool inline_image_outside(const Frame *frame, const InlineImageRaster *raster) {
    return raster->x >= frame->width || (int64_t)raster->y >= (int64_t)frame->height;
}

// Decodes an inline image and gives the size at which the frame draws it, or returns false when the data is missing or
// does not decode. Both draws use it, so they refuse and size the same images.
static bool inline_image_decode(const InlineImageRaster *raster, Picture *picture, double *drawn_width,
                                double *drawn_height) {
    if (!picture_decode(raster->data, raster->data_len, picture)) return false;
    if (!inline_image_drawn_size(picture, raster->width, raster->height, raster->preserve_aspect_ratio, drawn_width,
                                 drawn_height)) {
        picture_free(picture);
        return false;
    }
    return true;
}

// Paints an image scaled to its drawn size with its top left at (x, y) of the top-left pixels of the device context,
// over the pixels under it. Returns false when GDI fails.
static bool picture_paint(HDC dc, const Picture *picture, double x, double y, double width, double height) {
    Surface source = {0};
    if (!surface_create(&source, picture->width, picture->height, NULL)) return false;
    memcpy(source.pixels, picture->pixels, (size_t)picture->width * 4 * picture->height);
    Painter painter;
    if (!painter_begin(&painter, source.bitmap, NULL)) {
        surface_destroy(&source);
        return false;
    }
    BLENDFUNCTION blend;
    blend.BlendOp = AC_SRC_OVER;
    blend.BlendFlags = 0;
    blend.SourceConstantAlpha = 255;
    blend.AlphaFormat = AC_SRC_ALPHA;
    int left = (int)lround(x);
    int top = (int)lround(y);
    int right = (int)lround(x + width);
    int bottom = (int)lround(y + height);
    if (right <= left) right = left + 1;
    if (bottom <= top) bottom = top + 1;
    BOOL painted = AlphaBlend(dc, left, top, right - left, bottom - top, painter.dc, 0, 0, (int)picture->width,
                              (int)picture->height, blend);
    painter_end(&painter);
    surface_destroy(&source);
    return painted != FALSE;
}

// Converts UTF-8 text to UTF-16. The caller frees chars. Returns false for text that is not UTF-8.
typedef struct {
    WCHAR *chars;
    int length;
} Utf16;

static bool utf16_from(const uint8_t *text, uint32_t length, Utf16 *out) {
    if (length > INT_MAX) return false;
    int needed = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, (const char *)text, (int)length, NULL, 0);
    if (needed <= 0) return false;
    WCHAR *chars = malloc(sizeof(WCHAR) * (size_t)needed);
    if (!chars) return false;
    if (MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, (const char *)text, (int)length, chars, needed) != needed) {
        free(chars);
        return false;
    }
    out->chars = chars;
    out->length = needed;
    return true;
}

// The GDI font of a terminal font at a size in device pixels: the em height of the font is the size, as the absolute
// size of pango is on Linux. Grayscale antialiasing keeps the three channels of a pixel equal in their coverage, which
// the subpixel antialiasing of ClearType does not.
static HFONT font_create(const FrameFont *font, double size) {
    LONG em = (LONG)lround(size);
    if (em < 1) em = 1;
    return CreateFontW(-em, 0, 0, 0, FW_NORMAL, FALSE, FALSE, FALSE, DEFAULT_CHARSET, OUT_TT_PRECIS,
                       CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, FIXED_PITCH | FF_MODERN, font->face);
}

// The underline of the font selected into the device context: the middle of the underline above the baseline and its
// thickness, as CoreText states them. The outline metrics state the position of its top, as pango does.
static bool underline_metrics(HDC dc, double *position, double *thickness) {
    UINT size = GetOutlineTextMetricsW(dc, 0, NULL);
    if (size == 0) return false;
    OUTLINETEXTMETRICW *metrics = malloc(size);
    if (!metrics) return false;
    bool read = GetOutlineTextMetricsW(dc, size, metrics) != 0;
    if (read) {
        *thickness = (double)metrics->otmsUnderscoreSize;
        *position = (double)metrics->otmsUnderscorePosition - *thickness / 2;
    }
    free(metrics);
    return read;
}

// The shaped text of a cell in the font of the device context and its fallback fonts.
static bool text_shape(HDC dc, const Utf16 *text, SCRIPT_STRING_ANALYSIS *analysis) {
    *analysis = NULL;
    HRESULT result = ScriptStringAnalyse(dc, text->chars, text->length, text->length * 3 / 2 + 16, -1,
                                         SSA_GLYPHS | SSA_FALLBACK, 0, NULL, NULL, NULL, NULL, NULL, analysis);
    return SUCCEEDED(result);
}

#ifdef SOKSAK_DIAGNOSTICS
static void store_cell_bounds(RenderCell *cell, VtFrameRect bounds) {
    if (!cell || bounds.width <= 0 || bounds.height <= 0) return;
    cell->has_ink = 1;
    cell->ink_x = bounds.x;
    cell->ink_y = bounds.y;
    cell->ink_width = bounds.width;
    cell->ink_height = bounds.height;
}

// The count of fonts that draw the text: the terminal font when it has a glyph of a character, and a fallback font when
// it lacks one, as the runs of pango and CoreText count them.
static uint32_t text_font_runs(HDC dc, const Utf16 *text) {
    WORD *glyphs = malloc(sizeof(WORD) * (size_t)text->length);
    if (!glyphs) return 0;
    uint32_t runs = 0;
    if (GetGlyphIndicesW(dc, text->chars, text->length, glyphs, GGI_MARK_NONEXISTING_GLYPHS) != GDI_ERROR) {
        bool present = false;
        bool missing = false;
        for (int i = 0; i < text->length; i++) {
            if (glyphs[i] == 0xffff) {
                missing = true;
            } else {
                present = true;
            }
        }
        runs = (present ? 1u : 0u) + (missing ? 1u : 0u);
    }
    free(glyphs);
    return runs;
}

// Measures the ink of text drawn at (x, y) of the top-left pixels of the frame: it draws the text alone in white on
// black into a scratch DIB with a margin of span on each side and returns the pixels that the draw changed, in the
// bottom-left coordinates of the frame. GDI states no ink bounds of a run with fallback fonts, so the drawn pixels are
// the measure. Returns false when GDI fails.
static bool text_ink(const Frame *frame, HFONT font, const Utf16 *text, int x, int y, int span, VtFrameRect *ink) {
    *ink = rect_make(0, 0, 0, 0);
    int margin = span;
    int width = span * 3;
    int height = span * 3;
    Surface scratch = {0};
    if (!surface_create(&scratch, (uint32_t)width, (uint32_t)height, NULL)) return false;
    Painter painter;
    if (!painter_begin(&painter, scratch.bitmap, font)) {
        surface_destroy(&scratch);
        return false;
    }
    SetTextColor(painter.dc, RGB(255, 255, 255));
    SCRIPT_STRING_ANALYSIS analysis = NULL;
    bool drawn = text_shape(painter.dc, text, &analysis) &&
                 SUCCEEDED(ScriptStringOut(analysis, margin, margin, 0, NULL, 0, 0, FALSE));
    if (analysis) ScriptStringFree(&analysis);
    painter_end(&painter);
    if (drawn) {
        int left = width;
        int top = height;
        int right = -1;
        int bottom = -1;
        for (int row = 0; row < height; row++) {
            const uint8_t *line = scratch.pixels + (size_t)row * (size_t)width * 4;
            for (int col = 0; col < width; col++) {
                const uint8_t *pixel = line + (size_t)col * 4;
                if (pixel[0] == 0 && pixel[1] == 0 && pixel[2] == 0) continue;
                if (col < left) left = col;
                if (col > right) right = col;
                if (row < top) top = row;
                if (row > bottom) bottom = row;
            }
        }
        if (right >= left && bottom >= top) {
            double ink_left = (double)x - margin + left;
            double ink_top = (double)y - margin + top;
            double ink_height = (double)(bottom - top + 1);
            *ink = rect_make(ink_left, (double)frame->height - ink_top - ink_height, (double)(right - left + 1),
                             ink_height);
        }
    }
    surface_destroy(&scratch);
    return drawn;
}
#endif

int frame_draw(Frame *frame, Screen *screen, Metrics *metrics) {
    return frame_draw_with_inline_images(frame, screen, metrics, NULL, 0, NULL);
}

// Draws the screen with GDI and Uniscribe into a surface of the frame size. Without a row selection it draws the whole
// frame: the background, every cell, the inline images and the cursor. With a selection (one flag per screen row) it
// draws only the selected rows, each from a fill of its row box with the default background, as the strips of a strip
// frame; the frame then composes the images and the cursor itself.
static int frame_draw_gdi(Frame *frame, Surface *surface, Screen *screen, Metrics *metrics, InlineImageRaster *images,
                          uint32_t image_count, RenderOutput *render_output, const uint8_t *rows) {
#ifdef SOKSAK_DIAGNOSTICS
    if (render_output && (!render_output->cells || render_output->cell_capacity < screen->cell_count)) return -1;
#else
    (void)render_output;
#endif
    if (!metrics->font) return -1;
    HFONT font = font_create(metrics->font, metrics->font_size);
    if (!font) return -1;
    Painter painter;
    if (!painter_begin(&painter, surface->bitmap, font)) {
        DeleteObject(font);
        return -1;
    }
    int result = -1;
    int64_t clipped_row = -1;
    uint8_t *pixels = surface->pixels;
    RECT whole = frame_box(frame);
    double descent = metrics->descent;
    double underline_position = 0;
    double underline_thickness = 0;
    if (!underline_metrics(painter.dc, &underline_position, &underline_thickness)) goto done;
#ifdef SOKSAK_DIAGNOSTICS
    if (render_output) {
        render_output->cell_count = screen->cell_count;
        render_output->bytes_per_row = (size_t)frame->width * 4;
        render_output->ascent = metrics->ascent;
        render_output->descent = descent;
        render_output->leading = metrics->leading;
        render_output->underline_position = underline_position;
        render_output->underline_thickness = underline_thickness;
    }
#endif

    if (!rows) {
        pixels_fill(frame, pixels, rect_make(0, 0, frame->width, frame->height), whole, screen->default_background,
                    false);
    } else {
        for (uint32_t row = 0; row < screen->height; row++) {
            if (!rows[row]) continue;
            pixels_fill(frame, pixels,
                        rect_make(0, (double)frame->height - ((double)row + 1.0) * metrics->cell_height, frame->width,
                                  metrics->cell_height),
                        whole, screen->default_background, false);
        }
        // The margin below the rows holds the default background, so the strips cover the whole frame.
        double rows_height = (double)screen->height * metrics->cell_height;
        if (rows_height < (double)frame->height) {
            pixels_fill(frame, pixels, rect_make(0, 0, frame->width, (double)frame->height - rows_height), whole,
                        screen->default_background, false);
        }
    }

    // Each row is clipped to its row box, so ink that extends above or below its row stays in that row; the strip frame
    // draws the rows as separate strips and shows the same pixels.
    RECT row_box = whole;
    for (uint32_t i = 0; i < screen->cell_count; i++) {
        Cell *cell = &screen->cells[i];
        if (rows && (cell->row >= screen->height || !rows[cell->row])) continue;
        double x = cell->col * (double)metrics->cell_width;
        double y = (double)frame->height - ((double)cell->row + 1.0) * metrics->cell_height;
        if ((int64_t)cell->row != clipped_row) {
            if (clipped_row >= 0) RestoreDC(painter.dc, -1);
            clipped_row = -1;
            row_box = rect_pixels(frame, rect_make(0, y, frame->width, metrics->cell_height));
            if (SaveDC(painter.dc) == 0) goto done;
            clipped_row = cell->row;
            if (IntersectClipRect(painter.dc, row_box.left, row_box.top, row_box.right, row_box.bottom) == ERROR) {
                goto done;
            }
        }
#ifdef SOKSAK_DIAGNOSTICS
        RenderCell *render_cell = NULL;
        if (render_output) {
            render_cell = &render_output->cells[i];
            memset(render_cell, 0, sizeof(*render_cell));
            render_cell->row = cell->row;
            render_cell->col = cell->col;
            render_cell->width = cell->width;
        }
#endif
        const uint8_t *foreground = cell->has_fg ? cell->fg : screen->default_foreground;
        const uint8_t *background = cell->has_bg ? cell->bg : screen->default_background;
        bool background_drawn = cell->has_bg;
        if (cell->inverse) {
            const uint8_t *swapped = background;
            background = foreground;
            foreground = swapped;
            // The macOS frame fills a cell whose color is not the default background object; an inverse cell always
            // has another color object.
            background_drawn = true;
        }
#ifdef SOKSAK_DIAGNOSTICS
        if (render_cell) {
            memcpy(render_cell->foreground, foreground, sizeof(render_cell->foreground));
            memcpy(render_cell->background, background, sizeof(render_cell->background));
        }
#endif
        // The default background was filled already.
        if (background_drawn) {
            pixels_fill(frame, pixels, rect_make(x, y, metrics->cell_width * (double)cell->width, metrics->cell_height),
                        row_box, background, false);
        }

        if (cell->ch_len > 0 && cell->width > 0) {
            if (!cell->ch) goto done;
            // A space draws no ink, so it needs no shaping.
            bool space = cell->ch_len == 1 && cell->ch[0] == ' ';
            if (!space) {
                Utf16 text = {0};
                if (!utf16_from(cell->ch, cell->ch_len, &text)) goto done;
                SCRIPT_STRING_ANALYSIS analysis = NULL;
                if (!text_shape(painter.dc, &text, &analysis)) {
                    free(text.chars);
                    goto done;
                }
                // A wide character narrower than two cells (a fallback font of Hangul, for example) is centred in its
                // two cells without changing its size; a character wider than two cells starts at its cell.
                double offset = 0;
                const SIZE *extent = ScriptString_pSize(analysis);
                if (cell->width == 2 && extent) {
                    double advance = (double)extent->cx;
                    double span = metrics->cell_width * 2.0;
                    if (advance < span) offset = (span - advance) / 2;
                }
                // The baseline is descent above the bottom of the row, and the text starts ascent above it, in the
                // top-left pixels of GDI.
                int text_x = (int)lround(x + offset);
                int text_y = (int)lround((double)frame->height - (y + descent) - metrics->ascent);
                SetTextColor(painter.dc, RGB(foreground[0], foreground[1], foreground[2]));
                bool drawn = SUCCEEDED(ScriptStringOut(analysis, text_x, text_y, 0, NULL, 0, 0, FALSE));
                ScriptStringFree(&analysis);
#ifdef SOKSAK_DIAGNOSTICS
                if (drawn && render_cell) {
                    render_cell->font_run_count = text_font_runs(painter.dc, &text);
                    int span = (int)(metrics->cell_width * (cell->width > 2 ? cell->width : 2) + metrics->cell_height);
                    VtFrameRect ink;
                    drawn = text_ink(frame, font, &text, text_x, text_y, span, &ink);
                    if (drawn) store_cell_bounds(render_cell, ink);
                }
#endif
                free(text.chars);
                if (!drawn) goto done;
            }
        }

        // The underline spans the whole cell at the underline position and thickness of the font, no thinner than one
        // pixel.
        if (cell->underline && cell->width > 0) {
            double thickness = underline_thickness > 1.0 ? underline_thickness : 1.0;
            double top = y + descent + underline_position - thickness / 2;
            VtFrameRect underline = rect_make(x, top > y ? top : y, metrics->cell_width * (double)cell->width, thickness);
#ifdef SOKSAK_DIAGNOSTICS
            if (render_cell) {
                render_cell->has_underline = 1;
                render_cell->underline_x = underline.x;
                render_cell->underline_y = underline.y;
                render_cell->underline_width = underline.width;
                render_cell->underline_height = underline.height;
            }
#endif
            pixels_fill(frame, pixels, underline, row_box, foreground, false);
        }
    }
    if (clipped_row >= 0) RestoreDC(painter.dc, -1);
    clipped_row = -1;

    for (uint32_t i = 0; !rows && i < image_count; i++) {
        InlineImageRaster *raster = &images[i];
        if (!raster->visible || inline_image_outside(frame, raster)) continue;
        double width = 0;
        double height = 0;
        Picture picture = {0};
        if (!inline_image_decode(raster, &picture, &width, &height)) goto done;
        bool painted = picture_paint(painter.dc, &picture, raster->x, raster->y, width, height);
        picture_free(&picture);
        if (!painted) goto done;
    }

    // The cursor draws the one state that the service computed for this frame: the draw makes no timer or animation, and
    // a cursor outside the screen is not drawn.
    if (!rows && screen->cursor_visible && screen->cursor_blink_visible && screen->cursor_shape != 4 &&
        screen->cursor_col < screen->width && screen->cursor_row < screen->height) {
        double cursor_x = screen->cursor_col * (double)metrics->cell_width;
        double cursor_y = (double)frame->height - ((double)screen->cursor_row + 1.0) * metrics->cell_height;
        double cursor_width = metrics->cell_width * (double)screen->cursor_width;
        double cursor_height = metrics->cell_height;
#ifdef SOKSAK_DIAGNOSTICS
        if (render_output) {
            render_output->cursor_visible = 1;
            render_output->cursor_x = cursor_x;
            render_output->cursor_y = cursor_y;
            render_output->cursor_width = cursor_width;
            render_output->cursor_height = cursor_height;
            render_output->cursor_border = 0;
            render_output->cursor_blend_difference = screen->cursor_shape == 0;
            memcpy(render_output->cursor_color, screen->default_cursor, sizeof(render_output->cursor_color));
            if (screen->cursor_shape == 1) {
                render_output->cursor_height = 2.0;
            } else if (screen->cursor_shape == 2) {
                render_output->cursor_width = 2.0;
            } else if (screen->cursor_shape == 3) {
                render_output->cursor_border = 2.0;
            }
        }
#endif
        const uint8_t *color = screen->default_cursor;
        if (screen->cursor_shape == 1) {
            // The underline lies at the bottom of the cell.
            pixels_fill(frame, pixels, rect_make(cursor_x, cursor_y, cursor_width, 2.0), whole, color, false);
        } else if (screen->cursor_shape == 2) {
            pixels_fill(frame, pixels, rect_make(cursor_x, cursor_y, 2.0, cursor_height), whole, color, false);
        } else if (screen->cursor_shape == 0) {
            // A block fills its cells whatever the focus; the service already chose the unfocused shape (solid is a
            // block). The difference with white inverts the pixels under it.
            pixels_fill(frame, pixels, rect_make(cursor_x, cursor_y, cursor_width, cursor_height), whole, color, true);
        } else {
            double edge = 2.0;
            pixels_fill(frame, pixels, rect_make(cursor_x, cursor_y, cursor_width, edge), whole, color, false);
            pixels_fill(frame, pixels, rect_make(cursor_x, cursor_y + cursor_height - edge, cursor_width, edge), whole,
                        color, false);
            pixels_fill(frame, pixels, rect_make(cursor_x, cursor_y + edge, edge, cursor_height - 2.0 * edge), whole,
                        color, false);
            pixels_fill(frame, pixels,
                        rect_make(cursor_x + cursor_width - edge, cursor_y + edge, edge, cursor_height - 2.0 * edge),
                        whole, color, false);
        }
    }
#ifdef SOKSAK_DIAGNOSTICS
    else if (render_output) {
        render_output->cursor_visible = 0;
        render_output->cursor_blend_difference = 0;
        render_output->cursor_x = render_output->cursor_y = 0;
        render_output->cursor_width = render_output->cursor_height = 0;
        render_output->cursor_border = 0;
    }
#endif
    result = 0;

done:
    if (clipped_row >= 0) RestoreDC(painter.dc, -1);
    painter_end(&painter);
    DeleteObject(font);
    if (result == 0) pixels_opaque(frame, pixels, 0, frame->height);
    return result;
}

// A rectangle of pixels that a composition changes over the strips, in the order of the array: the overlay under an
// image, the color of a fill, or one minus the pixel for a difference fill, as the difference with white gives.
typedef enum { COMPOSE_OVERLAY, COMPOSE_FILL, COMPOSE_DIFFERENCE } ComposeKind;

typedef struct {
    uint32_t left;
    uint32_t top;
    uint32_t right;
    uint32_t bottom;
    uint8_t bgr[3];
    ComposeKind kind;
} ComposeRect;

// Appends a rectangle given in the bottom-left coordinates of the draw, with the pixels that rect_pixels gives.
static void compose_append(Buffer *rects, const Frame *frame, VtFrameRect rect, const uint8_t rgb[3], ComposeKind kind) {
    RECT pixels = rect_pixels(frame, rect);
    ComposeRect item;
    memset(&item, 0, sizeof(item));
    item.left = (uint32_t)pixels.left;
    item.top = (uint32_t)pixels.top;
    item.right = (uint32_t)pixels.right;
    item.bottom = (uint32_t)pixels.bottom;
    item.bgr[0] = rgb[2];
    item.bgr[1] = rgb[1];
    item.bgr[2] = rgb[0];
    item.kind = kind;
    buffer_append(rects, &item, sizeof(item));
}

// Composites the visible inline images into the overlay: it copies the strip pixels of every image rectangle into the
// overlay first, so a later image that overlaps an earlier one keeps the earlier image under it, then paints every image in
// order as the full draw paints it, and appends the rectangle of each image, limited to the frame, to rects. An image that
// does not decode returns -1.
static int frame_draw_overlay(Frame *frame, InlineImageRaster *images, uint32_t image_count, Buffer *rects) {
    size_t bytes_per_row = (size_t)frame->width * 4;
    Picture *decoded = image_count ? calloc(image_count, sizeof(Picture)) : NULL;
    double (*sizes)[2] = image_count ? calloc(image_count, sizeof(double[2])) : NULL;
    if (image_count && (!decoded || !sizes)) {
        free(decoded);
        free(sizes);
        return -1;
    }
    int result = 0;
    size_t first_rect = rects->length / sizeof(ComposeRect);
    for (uint32_t i = 0; result == 0 && i < image_count; i++) {
        InlineImageRaster *raster = &images[i];
        if (!raster->visible || inline_image_outside(frame, raster)) continue;
        Picture picture = {0};
        if (!inline_image_decode(raster, &picture, &sizes[i][0], &sizes[i][1])) {
            result = -1;
            break;
        }
        // Above the frame: no row of the image is on the frame.
        if (raster->y + ceil(sizes[i][1]) <= 0) {
            picture_free(&picture);
            continue;
        }
        decoded[i] = picture;
        ComposeRect item;
        memset(&item, 0, sizeof(item));
        item.left = raster->x;
        item.top = (uint32_t)(raster->y > 0 ? raster->y : 0);
        item.right = (uint32_t)fmin((double)frame->width, raster->x + ceil(sizes[i][0]));
        item.bottom = (uint32_t)fmin((double)frame->height, (double)raster->y + ceil(sizes[i][1]));
        item.kind = COMPOSE_OVERLAY;
        for (uint32_t y = item.top; y < item.bottom; y++) {
            memcpy(frame->overlay.pixels + y * bytes_per_row + item.left * 4,
                   frame->strips.pixels + y * bytes_per_row + item.left * 4, (size_t)(item.right - item.left) * 4);
        }
        buffer_append(rects, &item, sizeof(item));
    }
    size_t last_rect = rects->length / sizeof(ComposeRect);
    if (result == 0 && !rects->failed && last_rect > first_rect) {
        Painter painter;
        if (!painter_begin(&painter, frame->overlay.bitmap, NULL)) {
            result = -1;
        } else {
            for (uint32_t i = 0; result == 0 && i < image_count; i++) {
                if (decoded[i].pixels &&
                    !picture_paint(painter.dc, &decoded[i], images[i].x, images[i].y, sizes[i][0], sizes[i][1])) {
                    result = -1;
                }
            }
            painter_end(&painter);
        }
        // AlphaBlend computes the alpha of the result in steps that can leave an opaque pixel at 254.
        const ComposeRect *items = (const ComposeRect *)rects->bytes;
        for (size_t r = first_rect; result == 0 && r < last_rect; r++) {
            for (uint32_t y = items[r].top; y < items[r].bottom; y++) {
                uint8_t *row = frame->overlay.pixels + y * bytes_per_row;
                for (uint32_t x = items[r].left; x < items[r].right; x++) row[(size_t)x * 4 + 3] = 255;
            }
        }
    }
    for (uint32_t i = 0; i < image_count; i++) picture_free(&decoded[i]);
    free(decoded);
    free(sizes);
    return rects->failed ? -1 : result;
}

// Copies the strips into the section of the frame and applies the rectangles.
static void frame_compose(Frame *frame, const Buffer *rects) {
    size_t bytes_per_row = (size_t)frame->width * 4;
    uint8_t *pixels = frame->target.pixels;
    memcpy(pixels, frame->strips.pixels, bytes_per_row * frame->height);
    const ComposeRect *items = (const ComposeRect *)rects->bytes;
    for (size_t i = 0; i < rects->length / sizeof(ComposeRect); i++) {
        const ComposeRect *rect = &items[i];
        for (uint32_t y = rect->top; y < rect->bottom; y++) {
            uint8_t *row = pixels + y * bytes_per_row;
            if (rect->kind == COMPOSE_OVERLAY) {
                memcpy(row + rect->left * 4, frame->overlay.pixels + y * bytes_per_row + rect->left * 4,
                       (size_t)(rect->right - rect->left) * 4);
                continue;
            }
            for (uint32_t x = rect->left; x < rect->right; x++) {
                uint8_t *pixel = row + x * 4;
                for (int channel = 0; channel < 3; channel++) {
                    pixel[channel] =
                        rect->kind == COMPOSE_FILL ? rect->bgr[channel] : (uint8_t)(255 - pixel[channel]);
                }
                pixel[3] = 255;
            }
        }
    }
}

static void frame_forget_rows(Frame *frame) {
    for (uint32_t row = 0; row < frame->row_count; row++) free(frame->rows[row]);
    free(frame->rows);
    free(frame->row_lengths);
    frame->rows = NULL;
    frame->row_lengths = NULL;
    frame->row_count = 0;
}

// Draws the screen from strips. The cell loop of the full draw draws the rows whose cells differ from the cells their
// strip was drawn with into the strips; frame_compose copies the strips into the section, which also fills the margin
// below the rows with the default background, copies the inline images that frame_draw_overlay composited, and draws the
// cursor with the fills of the full draw. It collects no render metadata (-3).
static int frame_draw_strips(Frame *frame, Screen *screen, Metrics *metrics, InlineImageRaster *images, uint32_t image_count,
                             RenderOutput *render_output) {
    if (render_output) return -3;
    // A change of the frame, the font or the default colors draws every strip.
    Buffer configuration = {0};
    buffer_append(&configuration, &frame->width, sizeof(frame->width));
    buffer_append(&configuration, &frame->height, sizeof(frame->height));
    buffer_append(&configuration, &screen->width, sizeof(screen->width));
    buffer_append(&configuration, &screen->height, sizeof(screen->height));
    buffer_append(&configuration, &metrics->cell_width, sizeof(metrics->cell_width));
    buffer_append(&configuration, &metrics->cell_height, sizeof(metrics->cell_height));
    buffer_append(&configuration, &metrics->font_size, sizeof(metrics->font_size));
    buffer_append(&configuration, &metrics->font, sizeof(metrics->font));
    buffer_append(&configuration, screen->default_foreground, 3);
    buffer_append(&configuration, screen->default_background, 3);
    if (configuration.failed) {
        buffer_free(&configuration);
        return -1;
    }
    if (!frame->configuration || frame->configuration_length != configuration.length ||
        memcmp(frame->configuration, configuration.bytes, configuration.length) != 0) {
        frame_forget_rows(frame);
        free(frame->configuration);
        frame->configuration = configuration.bytes;
        frame->configuration_length = configuration.length;
    } else {
        buffer_free(&configuration);
    }
    Buffer *cells = calloc(screen->height ? screen->height : 1, sizeof(Buffer));
    uint8_t *selection = calloc(screen->height ? screen->height : 1, 1);
    if (!cells || !selection) {
        free(cells);
        free(selection);
        return -1;
    }
    int result = 0;
    for (uint32_t i = 0; i < screen->cell_count; i++) {
        Cell *cell = &screen->cells[i];
        if (cell->row >= screen->height) {
            result = -1;
            break;
        }
        Buffer *data = &cells[cell->row];
        buffer_append(data, &cell->col, sizeof(cell->col));
        buffer_append(data, &cell->width, sizeof(cell->width));
        buffer_append(data, &cell->ch_len, sizeof(cell->ch_len));
        if (cell->ch_len > 0 && cell->ch) buffer_append(data, cell->ch, cell->ch_len);
        buffer_append(data, cell->fg, 3);
        buffer_append(data, cell->bg, 3);
        uint8_t flags[4];
        flags[0] = cell->has_fg;
        flags[1] = cell->has_bg;
        flags[2] = cell->inverse;
        flags[3] = cell->underline;
        buffer_append(data, flags, sizeof(flags));
    }
    uint32_t count = 0;
    for (uint32_t row = 0; result == 0 && row < screen->height; row++) {
        if (cells[row].failed) {
            result = -1;
            break;
        }
        if (row < frame->row_count && frame->row_lengths[row] == cells[row].length &&
            (cells[row].length == 0 || memcmp(frame->rows[row], cells[row].bytes, cells[row].length) == 0)) {
            continue;
        }
        selection[row] = 1;
        count++;
    }
    if (result == 0 && count > 0) {
        result = frame_draw_gdi(frame, &frame->strips, screen, metrics, NULL, 0, NULL, selection);
        if (result != 0) {
            // A strip that failed holds unknown pixels, so the next draw draws every strip.
            frame_forget_rows(frame);
        } else {
            uint8_t **rows = calloc(screen->height ? screen->height : 1, sizeof(uint8_t *));
            size_t *lengths = calloc(screen->height ? screen->height : 1, sizeof(size_t));
            if (!rows || !lengths) {
                free(rows);
                free(lengths);
                frame_forget_rows(frame);
                result = -1;
            } else {
                frame_forget_rows(frame);
                for (uint32_t row = 0; row < screen->height; row++) {
                    rows[row] = cells[row].bytes;
                    lengths[row] = cells[row].length;
                    cells[row].bytes = NULL;
                }
                frame->rows = rows;
                frame->row_lengths = lengths;
                frame->row_count = screen->height;
            }
        }
    }
    for (uint32_t row = 0; row < screen->height; row++) buffer_free(&cells[row]);
    free(cells);
    free(selection);
    if (result != 0) return result;
    frame->strips_drawn = count;

    // The inline images are composited by the draw over a copy of the strip pixels under them, so their pixels equal the
    // full frame; frame_compose copies these rectangles over the strips.
    Buffer rects = {0};
    if (image_count > 0) {
        result = frame_draw_overlay(frame, images, image_count, &rects);
        if (result != 0) {
            buffer_free(&rects);
            return result;
        }
    }
    if (screen->cursor_visible && screen->cursor_blink_visible && screen->cursor_shape != 4 &&
        screen->cursor_col < screen->width && screen->cursor_row < screen->height) {
        double cursor_x = screen->cursor_col * (double)metrics->cell_width;
        double cursor_y = (double)frame->height - ((double)screen->cursor_row + 1.0) * metrics->cell_height;
        double cursor_width = metrics->cell_width * (double)screen->cursor_width;
        double cursor_height = metrics->cell_height;
        const uint8_t *color = screen->default_cursor;
        if (screen->cursor_shape == 1) {
            compose_append(&rects, frame, rect_make(cursor_x, cursor_y, cursor_width, 2.0), color, COMPOSE_FILL);
        } else if (screen->cursor_shape == 2) {
            compose_append(&rects, frame, rect_make(cursor_x, cursor_y, 2.0, cursor_height), color, COMPOSE_FILL);
        } else if (screen->cursor_shape == 0) {
            const uint8_t white[3] = {255, 255, 255};
            compose_append(&rects, frame, rect_make(cursor_x, cursor_y, cursor_width, cursor_height), white,
                           COMPOSE_DIFFERENCE);
        } else {
            double edge = 2.0;
            compose_append(&rects, frame, rect_make(cursor_x, cursor_y, cursor_width, edge), color, COMPOSE_FILL);
            compose_append(&rects, frame, rect_make(cursor_x, cursor_y + cursor_height - edge, cursor_width, edge), color,
                           COMPOSE_FILL);
            compose_append(&rects, frame, rect_make(cursor_x, cursor_y + edge, edge, cursor_height - 2.0 * edge), color,
                           COMPOSE_FILL);
            compose_append(&rects, frame,
                           rect_make(cursor_x + cursor_width - edge, cursor_y + edge, edge, cursor_height - 2.0 * edge),
                           color, COMPOSE_FILL);
        }
    }
    if (rects.failed) {
        buffer_free(&rects);
        return -1;
    }
    frame_compose(frame, &rects);
    buffer_free(&rects);
    return 0;
}

int frame_draw_with_inline_images(Frame *frame, Screen *screen, Metrics *metrics, InlineImageRaster *images,
                                  uint32_t image_count, RenderOutput *render_output) {
    if (!frame || !screen || !metrics) return -1;
    if (frame->strips.bitmap) return frame_draw_strips(frame, screen, metrics, images, image_count, render_output);
    return frame_draw_gdi(frame, &frame->target, screen, metrics, images, image_count, render_output, NULL);
}

void frame_drop(Frame *frame) {
    if (!frame) return;
    // The section stays open until the DIB that maps it is deleted.
    surface_destroy(&frame->target);
    if (frame->section) CloseHandle(frame->section);
    surface_destroy(&frame->strips);
    surface_destroy(&frame->overlay);
    frame_forget_rows(frame);
    free(frame->configuration);
    free(frame);
}

// The search of an installed font family by its name.
typedef struct {
    const WCHAR *wanted;
    WCHAR found[LF_FACESIZE];
    bool matched;
} FontSearch;

static int CALLBACK font_found(const LOGFONTW *logical, const TEXTMETRICW *metric, DWORD type, LPARAM data) {
    (void)metric;
    FontSearch *search = (FontSearch *)data;
    // A raster font has no outline metrics, which the underline of the draw reads.
    if (type & RASTER_FONTTYPE) return 1;
    if (_wcsicmp(logical->lfFaceName, search->wanted) != 0) return 1;
    wcsncpy_s(search->found, LF_FACESIZE, logical->lfFaceName, _TRUNCATE);
    search->matched = true;
    return 0;
}

// The installed outline font whose family name equals wanted, ignoring case as GDI does, or NULL. GDI selects a family
// by a face name of at most LF_FACESIZE - 1 characters, so a longer name is not installed for the draw.
static FrameFont *font_installed(const WCHAR *wanted) {
    size_t length = wcslen(wanted);
    if (length == 0 || length >= LF_FACESIZE) return NULL;
    HDC dc = CreateCompatibleDC(NULL);
    if (!dc) return NULL;
    LOGFONTW logical;
    memset(&logical, 0, sizeof(logical));
    logical.lfCharSet = DEFAULT_CHARSET;
    wcsncpy_s(logical.lfFaceName, LF_FACESIZE, wanted, _TRUNCATE);
    FontSearch search;
    memset(&search, 0, sizeof(search));
    search.wanted = wanted;
    EnumFontFamiliesExW(dc, &logical, font_found, (LPARAM)&search, 0);
    DeleteDC(dc);
    if (!search.matched) return NULL;
    int needed = WideCharToMultiByte(CP_UTF8, 0, search.found, -1, NULL, 0, NULL, NULL);
    if (needed <= 0) return NULL;
    FrameFont *font = calloc(1, sizeof(FrameFont));
    char *family = malloc((size_t)needed);
    if (!font || !family ||
        WideCharToMultiByte(CP_UTF8, 0, search.found, -1, family, needed, NULL, NULL) != needed) {
        free(font);
        free(family);
        return NULL;
    }
    wcsncpy_s(font->face, LF_FACESIZE, search.found, _TRUNCATE);
    font->family = family;
    return font;
}

FrameFont *frame_font_system_monospace(void) {
    // Windows keeps no fixed-pitch font of the user; the font of the console of Windows is Consolas, which every
    // installation of Windows since Vista carries.
    return font_installed(L"Consolas");
}

FrameFont *frame_font_named(const char *family) {
    if (!family || family[0] == '\0') return NULL;
    Utf16 wanted = {0};
    size_t length = strlen(family);
    if (length > UINT32_MAX || !utf16_from((const uint8_t *)family, (uint32_t)length, &wanted)) return NULL;
    WCHAR *terminated = realloc(wanted.chars, sizeof(WCHAR) * ((size_t)wanted.length + 1));
    if (!terminated) {
        free(wanted.chars);
        return NULL;
    }
    terminated[wanted.length] = L'\0';
    FrameFont *font = font_installed(terminated);
    free(terminated);
    return font;
}

char *frame_font_family(const FrameFont *font) {
    if (!font) return NULL;
    return _strdup(font->family);
}

void frame_font_drop(FrameFont *font) {
    if (!font) return;
    free(font->family);
    free(font);
}

Metrics frame_metrics(const FrameFont *frame_font, double font_size, double scale) {
    Metrics metrics;
    memset(&metrics, 0, sizeof(metrics));
    if (!frame_font) return metrics;
    double scaled_font_size = font_size * scale;
    HFONT font = font_create(frame_font, scaled_font_size);
    if (!font) return metrics;
    HDC dc = CreateCompatibleDC(NULL);
    HGDIOBJ previous = dc ? SelectObject(dc, font) : NULL;
    if (selected(previous)) {
        TEXTMETRICW text_metrics;
        SIZE extent;
        // The cell width is the advance of 'M'; the height of a line is the ascent, the descent and the external leading
        // of the font, and the leading is that gap.
        if (GetTextMetricsW(dc, &text_metrics) && GetTextExtentPoint32W(dc, L"M", 1, &extent)) {
            metrics.cell_width = (uint32_t)extent.cx;
            metrics.ascent = (double)text_metrics.tmAscent;
            metrics.descent = (double)text_metrics.tmDescent;
            metrics.leading = (double)text_metrics.tmExternalLeading;
            metrics.cell_height = (uint32_t)ceil(metrics.ascent + metrics.descent + metrics.leading);
            metrics.font_size = scaled_font_size;
            metrics.font = frame_font;
        }
        SelectObject(dc, previous);
    }
    if (dc) DeleteDC(dc);
    DeleteObject(font);
    return metrics;
}

int frame_pixel(Frame *frame, uint32_t x, uint32_t y, uint8_t *out) {
    if (!frame || !frame->target.pixels || !out) return -1;
    if (x >= frame->width || y >= frame->height) return -1;
    GdiFlush();
    const uint8_t *pixel = frame->target.pixels + (size_t)y * frame->width * 4 + (size_t)x * 4;
    memcpy(out, pixel, 4);
    return 0;
}
