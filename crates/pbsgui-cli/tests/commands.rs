use clap::{CommandFactory, Parser};
use pbsgui_cli::args::Cli;

#[test]
fn command_tree_is_consistent_and_covers_documented_operations() {
    Cli::command().debug_assert();
    for command in [
        vec!["status"],
        vec!["jobs", "list"],
        vec!["jobs", "create"],
        vec!["jobs", "edit", "j"],
        vec!["jobs", "schedule", "j"],
        vec!["jobs", "save", "--file", "job.json"],
        vec!["jobs", "delete", "j", "--yes"],
        vec!["jobs", "run", "j"],
        vec!["jobs", "cancel", "j"],
        vec!["jobs", "watch"],
        vec!["pbs", "add"],
        vec!["pbs", "edit", "p"],
        vec!["pbs", "test", "p", "--prompt-secret"],
        vec!["sql", "discover", "--network", "--target", "sql01"],
        vec!["sql", "probe", "s"],
        vec!["sql", "check", "s"],
        vec!["sql", "credentials", "s"],
        vec!["sql", "credentials", "--plan", "plan.json", "--apply"],
        vec!["sql", "pending"],
        vec!["sql", "readiness", "s", "--database", "Orders"],
        vec!["users", "list"],
        vec!["bootstrap-key"],
        vec!["snapshots", "list", "j", "--database", "db"],
        vec!["snapshots", "files", "j", "--backup-time", "123"],
        vec!["snapshots", "window", "j", "db"],
        vec![
            "restore",
            "files",
            "j",
            "--backup-time",
            "123",
            "--destination",
            "C:\\Restore",
            "--path",
            "report.csv",
        ],
        vec![
            "restore",
            "sql",
            "j",
            "db",
            "--target-database",
            "copy",
            "--unix-time",
            "123",
            "--restore-username",
            "temporary-admin",
        ],
        vec![
            "restore",
            "sql-files",
            "j",
            "db",
            "--backup-time",
            "123",
            "--destination",
            "C:\\Restore",
        ],
        vec!["keys", "show", "j"],
        vec!["keys", "generate", "j", "--reveal"],
        vec!["keys", "import", "j", "--secret-file", "-", "--yes"],
        vec!["notifications", "configure"],
        vec!["notifications", "test", "email"],
        vec!["metrics", "configure"],
        vec!["relay"],
        vec!["engine-service", "status"],
        vec!["web", "set", "--listen", "127.0.0.1:8079"],
        vec!["request", "--file", "-"],
    ] {
        let mut args = vec!["pbsgui-cli"];
        args.extend(command);
        assert!(Cli::try_parse_from(&args).is_ok(), "{args:?}");
    }
}

#[test]
fn mutually_exclusive_and_invalid_options_fail_before_contacting_the_engine() {
    for args in [
        vec!["restore", "sql", "j", "db", "--target-database", "copy"],
        vec![
            "restore",
            "sql",
            "j",
            "db",
            "--target-database",
            "copy",
            "--backup-time",
            "1",
            "--unix-time",
            "2",
        ],
        vec![
            "pbs",
            "test",
            "p",
            "--secret-file",
            "secret",
            "--prompt-secret",
        ],
        vec!["jobs", "watch", "--interval", "0"],
        vec!["--timeout", "0", "status"],
    ] {
        assert!(Cli::try_parse_from(std::iter::once("pbsgui-cli").chain(args)).is_err());
    }
}
