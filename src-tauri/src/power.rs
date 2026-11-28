//! Whether the Mac is running on battery, via the built-in `pmset` tool.

/// True when `pmset -g batt` output says the Mac draws from its battery.
fn parse_on_battery(pmset_output: &str) -> bool {
    pmset_output.lines().next().is_some_and(|l| l.contains("'Battery Power'"))
}

/// If pmset fails, assume AC power so indexing never gets stuck paused.
pub fn on_battery() -> bool {
    std::process::Command::new("/usr/bin/pmset")
        .args(["-g", "batt"])
        .output()
        .is_ok_and(|o| parse_on_battery(&String::from_utf8_lossy(&o.stdout)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_power_source_from_pmset() {
        let ac = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=27066467)\t22%; charging; 2:24 remaining present: true\n";
        let batt = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=27066467)\t80%; discharging; 5:10 remaining present: true\n";
        assert!(!parse_on_battery(ac));
        assert!(parse_on_battery(batt));
        // A desktop Mac or unexpected output counts as AC.
        assert!(!parse_on_battery(""));
        assert!(!parse_on_battery("Now drawing from 'UPS Power'\n"));
    }
}
