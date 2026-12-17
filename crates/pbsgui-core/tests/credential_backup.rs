#![cfg(windows)]
// Use a unique credential namespace; never read or alter installed engine credentials.
#[test]
fn native_credential_snapshot_is_complete_and_excludes_other_namespaces() {
    use pbsgui_core::{secrets, Profile};
    let name =
        Box::leak(format!("pbsgui-configuration-test-{}", std::process::id()).into_boxed_str());
    pbsgui_core::set_profile(Profile {
        config_subdir: name,
        keyring_service: name,
    });
    let foreign_name = format!("{name}-other");
    let foreign = keyring::Entry::new(&foreign_name, "foreign-fixture").unwrap();
    struct Cleanup {
        foreign: keyring::Entry,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = secrets::delete("fixture:first");
            let _ = secrets::delete("fixture:second");
            let _ = self.foreign.delete_credential();
        }
    }
    let cleanup = Cleanup { foreign };
    secrets::set("fixture:first", "first fixture secret").unwrap();
    secrets::set("fixture:second", "second fixture secret").unwrap();
    cleanup
        .foreign
        .set_password("foreign fixture secret")
        .unwrap();
    let snapshot = secrets::snapshot().unwrap();
    assert_eq!(snapshot.len(), 2);
    assert_eq!(snapshot["fixture:first"], "first fixture secret");
    assert_eq!(snapshot["fixture:second"], "second fixture secret");
    assert!(!snapshot.contains_key("foreign-fixture"));
}
