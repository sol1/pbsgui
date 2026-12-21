use super::*;
#[tokio::test]
#[ignore = "Read-only live GitHub release download into the isolated test configuration directory"]
async fn live_github_download_verifies_the_canonical_repository_package() {
    crate::config::ensure_dirs().unwrap();
    let mut state = State::default();
    let settings = UpdateSettings::default();
    check_inner(&settings, &mut state).await.unwrap();
    let release = state
        .available
        .as_ref()
        .expect("A completed published release must be available")
        .clone();
    download_inner(&settings, &mut state).await.unwrap();
    assert_eq!(
        file_hash(&package_path(&release).unwrap()).unwrap(),
        state.downloaded_sha256.unwrap()
    );
    assert!(!state.installing);
}
fn at(value: &str) -> i64 {
    value.parse::<Timestamp>().unwrap().as_second()
}
#[test]
fn weekly_windows_include_selected_days_and_expire_without_late_installation() {
    let mut settings = UpdateSettings {
        schedule: UpdateSchedule::Weekly {
            days: vec![1, 3],
            hour: 3,
            minute: 0,
        },
        ..Default::default()
    };
    let zone = TimeZone::get("America/Chicago").unwrap();
    assert!(install_slot_in(&settings, at("2026-12-21T09:00:00Z"), &zone).is_some());
    assert!(install_slot_in(&settings, at("2026-12-22T09:00:00Z"), &zone).is_none());
    assert!(install_slot_in(&settings, at("2026-12-21T08:59:59Z"), &zone).is_none());
    assert!(install_slot_in(&settings, at("2026-12-21T11:00:00Z"), &zone).is_none());
    settings.schedule = UpdateSchedule::Weekly {
        days: vec![1],
        hour: 23,
        minute: 30,
    };
    assert!(install_slot_in(&settings, at("2026-12-22T06:00:00Z"), &zone).is_some());
}
#[test]
fn monthly_dates_and_first_or_last_weekdays_handle_short_months() {
    let zone = TimeZone::UTC;
    let mut settings = UpdateSettings {
        schedule: UpdateSchedule::Monthly {
            day: 1,
            hour: 3,
            minute: 0,
        },
        ..Default::default()
    };
    assert!(install_slot_in(&settings, at("2027-02-01T03:00:00Z"), &zone).is_some());
    settings.schedule = UpdateSchedule::MonthlyWeekday {
        week: 1,
        weekday: 1,
        hour: 3,
        minute: 0,
    };
    assert!(install_slot_in(&settings, at("2027-03-01T03:00:00Z"), &zone).is_some());
    assert!(install_slot_in(&settings, at("2027-03-08T03:00:00Z"), &zone).is_none());
    settings.schedule = UpdateSchedule::MonthlyWeekday {
        week: -1,
        weekday: 1,
        hour: 3,
        minute: 0,
    };
    assert!(install_slot_in(&settings, at("2027-03-29T03:00:00Z"), &zone).is_some());
    assert!(install_slot_in(&settings, at("2027-03-22T03:00:00Z"), &zone).is_none());
    settings.schedule = UpdateSchedule::Monthly {
        day: 31,
        hour: 3,
        minute: 0,
    };
    assert!(install_slot_in(&settings, at("2027-02-28T03:00:00Z"), &zone).is_some());
}
#[test]
fn daylight_saving_windows_have_one_slot_per_local_date() {
    let settings = UpdateSettings {
        schedule: UpdateSchedule::Daily {
            hour: 1,
            minute: 30,
        },
        install_window_minutes: 180,
        ..Default::default()
    };
    let zone = TimeZone::get("America/Chicago").unwrap();
    assert!(install_slot_in(&settings, at("2027-11-07T06:30:00Z"), &zone).is_some());
    assert_eq!(
        install_slot_in(&settings, at("2027-11-07T06:30:00Z"), &zone),
        install_slot_in(&settings, at("2027-11-07T07:30:00Z"), &zone)
    );
}
fn release(tag: &str, prerelease: bool, complete: bool) -> Value {
    let asset = format!("pbsgui-windows-{tag}-windows-x64.zip");
    let mut assets = vec![json!({"name":asset,"state":"uploaded","size":100})];
    if complete {
        assets.push(json!({"name":format!("{asset}.sha256"),"state":"uploaded","size":100}));
    }
    json!({"tag_name":tag,"draft":false,"prerelease":prerelease,"assets":assets})
}
#[test]
fn discovery_uses_numeric_versions_and_only_completed_assets_in_the_selected_channel() {
    let settings = UpdateSettings::default();
    let releases = json!([
        release("v0.4.0-cormier-core.9", true, true),
        release("v0.4.0-cormier-core.20", true, false),
        release("v0.4.0-cormier-core.19", true, true)
    ]);
    assert_eq!(
        choose_release(&releases, &settings, "0.4.0-cormier-core.18 (build)")
            .unwrap()
            .tag,
        "v0.4.0-cormier-core.19"
    );
    assert!(choose_release(
        &releases,
        &UpdateSettings {
            include_prereleases: false,
            ..settings
        },
        "0.4.0-cormier-core.18"
    )
    .is_none());
    assert!(choose_release(&releases, &UpdateSettings::default(), "0.4.0").is_none());
    assert!(choose_release(&releases, &UpdateSettings::default(), "unknown").is_none());
}
#[test]
fn checksum_is_bound_to_the_exact_asset_and_invalid_settings_are_rejected() {
    assert!(checksum(
        format!("{}  expected.zip", "a".repeat(64)).as_bytes(),
        "expected.zip"
    )
    .is_ok());
    assert!(checksum(
        format!("{}  other.zip", "a".repeat(64)).as_bytes(),
        "expected.zip"
    )
    .is_err());
    assert!(checksum(b"bad  expected.zip", "expected.zip").is_err());
    assert!(validate(&UpdateSettings {
        auto_install: true,
        ..Default::default()
    })
    .is_err());
    assert!(validate(&UpdateSettings {
        schedule: UpdateSchedule::Weekly {
            days: vec![],
            hour: 3,
            minute: 0
        },
        ..Default::default()
    })
    .is_err());
    assert!(validate(&UpdateSettings {
        auto_install: true,
        auto_download: true,
        ..Default::default()
    })
    .is_ok());
}
