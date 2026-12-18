use pbsgui_core::accounts::{Role, Store};
fn fixture() -> (tempfile::TempDir, Store, String) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path().join("users.json"));
    let key = store.setup_key().unwrap();
    (dir, store, key)
}
#[test]
fn initial_key_cannot_be_used_as_a_password_and_only_one_master_is_created() {
    let (_dir, store, key) = fixture();
    assert!(store.verify("admin", &key).is_err());
    assert!(store
        .bootstrap("wrong", "admin", "long fixture password")
        .is_err());
    assert!(store.bootstrap(&key, "admin", "short").is_err());
    let a = store.clone();
    let b = store.clone();
    let k = key.clone();
    let first = std::thread::spawn(move || a.bootstrap(&k, "first", "first fixture password"));
    let second = std::thread::spawn(move || b.bootstrap(&key, "second", "second fixture password"));
    assert_ne!(
        first.join().unwrap().is_ok(),
        second.join().unwrap().is_ok()
    );
    assert_eq!(store.users().unwrap().len(), 1);
    assert!(store.users().unwrap()[0].master);
    assert!(store.setup_key().is_err());
}
#[test]
fn accounts_persist_hashes_preserve_master_and_revoke_revisions() {
    let (dir, store, key) = fixture();
    store
        .bootstrap(&key, "Master", "master fixture password")
        .unwrap();
    store
        .save(
            "operator",
            Role::Config,
            true,
            Some("operator fixture password"),
        )
        .unwrap();
    let reopened = Store::at(dir.path().join("users.json"));
    let before = reopened
        .verify("OPERATOR", "operator fixture password")
        .unwrap();
    assert_eq!(before.role, Role::Config);
    assert!(reopened
        .verify("missing", "operator fixture password")
        .is_err());
    assert!(store.save("master", Role::ReadOnly, true, None).is_err());
    assert!(store.delete("master").is_err());
    store
        .change_password(
            "operator",
            "operator fixture password",
            "new operator password",
        )
        .unwrap();
    assert!(reopened
        .verify("operator", "operator fixture password")
        .is_err());
    assert!(
        reopened
            .verify("operator", "new operator password")
            .unwrap()
            .revision
            > before.revision
    );
    store.save("operator", Role::ReadOnly, false, None).unwrap();
    assert!(reopened
        .verify("operator", "new operator password")
        .is_err());
    let bytes = std::fs::read_to_string(dir.path().join("users.json")).unwrap();
    assert!(bytes.contains("$argon2id$"));
    for secret in [
        &key,
        "master fixture password",
        "operator fixture password",
        "new operator password",
    ] {
        assert!(!bytes.contains(secret));
    }
    assert!(!serde_json::to_string(&reopened.users().unwrap())
        .unwrap()
        .contains("password_hash"));
}
#[test]
fn damaged_store_cannot_be_silently_reinitialized() {
    let (dir, store, _) = fixture();
    let path = dir.path().join("users.json");
    std::fs::write(&path, "not json").unwrap();
    assert!(store.initialized().is_err());
    assert!(store.setup_key().is_err());
    assert_eq!(std::fs::read_to_string(path).unwrap(), "not json");
}
