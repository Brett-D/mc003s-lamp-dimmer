use std::process::Command;

#[test]
fn demo_stops_at_the_budget_or_after_servicing_the_timer() {
    for (args, expected) in [
        (
            &["demo", "5"][..],
            "stop=limit steps=5 cycles=6 interrupts=0",
        ),
        (&["demo"][..], "stop=sleep steps=15 cycles=18 interrupts=1"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_mc003s-emulator"))
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(output.stdout.starts_with(expected.as_bytes()));
    }
}

#[test]
fn invalid_budgets_and_missing_files_fail_without_echoing_arguments() {
    for args in [
        ["demo", "0"],
        ["demo", "10000001"],
        ["demo", "not-a-number"],
        ["run", "missing-local-input.bin"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_mc003s-emulator"))
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.starts_with("error:"));
        if args[0] == "run" {
            assert!(!error.contains(args[1]));
        }
    }
}
