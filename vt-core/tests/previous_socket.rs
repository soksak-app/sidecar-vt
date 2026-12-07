// The removal of the socket of a previous service reports a failed check of its endpoint file.
#[path = "support/events_test.rs"]
mod events_test;

use soksak_sidecar_vt_core::service::remove_previous_socket;

// A check of the endpoint file that fails is not an absence and is recorded. On Unix a service folder without search
// permission makes the check fail. Windows lets every user pass through a folder that it cannot read, so there the folder
// name holds a NUL, which no call of Windows accepts (S331).
#[test]
fn a_failed_check_of_the_previous_endpoint_is_recorded() {
    let events = events_test::TestEvents::new();
    let folder = tempfile::tempdir().expect("create the service folder");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let service_dir = folder.path().join("service");
        std::fs::create_dir(&service_dir).expect("create the service directory");
        std::fs::write(service_dir.join("endpoint.json"), "{}").expect("write the endpoint");
        std::fs::set_permissions(&service_dir, std::fs::Permissions::from_mode(0o000))
            .expect("remove the search permission");
        remove_previous_socket(&service_dir, &events.handle());
        std::fs::set_permissions(&service_dir, std::fs::Permissions::from_mode(0o755))
            .expect("restore the search permission");
    }
    #[cfg(windows)]
    remove_previous_socket(&folder.path().join("service\0"), &events.handle());
    let lines = events.lines();
    assert!(
        lines
            .iter()
            .any(|line| line["event"] == "sidecar.vt.record.error"
                && line["fields"]["text"]
                    .as_str()
                    .is_some_and(|text| text.starts_with("previous endpoint:"))),
        "the failed check was not recorded: {lines:?}"
    );
}
