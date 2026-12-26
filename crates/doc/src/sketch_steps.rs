//! Which History step a sketch command belongs to.

use crate::{HistoryStep, ItemId};

/// The sketch step, behind trailing quiet steps (such as Show/Hide), that a command on `sketch` grows. `ids` and
/// `counters` are the document's next id and name counters after the command ran. Both must still be the last quiet
/// step's, so the command made nothing: a rebuild runs it before the quiet steps, so item ids would change.
pub fn step_to_grow(steps: &[HistoryStep], sketch: ItemId, ids: u64, counters: [u32; 4]) -> Option<usize> {
    steps.last().filter(|s| s.quiet && s.ids == ids && s.counters == Some(counters))?;
    let index = steps.iter().rposition(|s| !s.quiet)?;
    let step = &steps[index];
    let grows = step.kind == "sketch" && step.sketch == Some(sketch) && !step.suppressed && step.error.is_none();
    grows.then_some(index)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::step_to_grow;
    use crate::{HistoryStep, ItemId, LogEntry};

    const NAMES: [u32; 4] = [2, 2, 0, 0];

    fn entry(command: &str, params: serde_json::Value) -> LogEntry {
        LogEntry { command: command.into(), params, selection: Vec::new(), active_sketch: None, refs: Vec::new() }
    }

    fn sketch_step(ids: u64) -> HistoryStep {
        HistoryStep {
            label: "Sketch 02".into(),
            kind: "sketch".into(),
            sketch: Some(ItemId(9)),
            entries: vec![entry("circle", json!({}))],
            ids,
            counters: Some(NAMES),
            ..HistoryStep::default()
        }
    }

    fn quiet(command: &str, params: serde_json::Value) -> HistoryStep {
        HistoryStep {
            kind: command.into(),
            quiet: true,
            entries: vec![entry(command, params)],
            ids: 10,
            counters: Some(NAMES),
            ..HistoryStep::default()
        }
    }

    fn grows(steps: &[HistoryStep]) -> Option<usize> {
        step_to_grow(steps, ItemId(9), 10, NAMES)
    }

    #[test]
    fn quiet_steps_do_not_end_a_sketch_step() {
        let shown = quiet("show_hide", json!({"items": [2]}));
        let units = quiet("set_units", json!({"units": "Inch"}));
        assert_eq!(grows(&[sketch_step(10), shown.clone()]), Some(0));
        assert_eq!(grows(&[sketch_step(10), shown, units]), Some(0));
        assert_eq!(grows(&[sketch_step(10)]), None, "nothing to look past: the caller grows the latest step itself");
    }

    #[test]
    fn a_listed_step_ends_a_sketch_step() {
        let listed = HistoryStep { quiet: false, ..quiet("extrude", json!({})) };
        assert_eq!(grows(&[sketch_step(10), listed, quiet("show_hide", json!({"items": [2]}))]), None);
    }

    #[test]
    fn a_command_that_made_an_item_does_not_join() {
        let steps = [sketch_step(10), quiet("show_hide", json!({"items": [2]}))];
        assert_eq!(step_to_grow(&steps, ItemId(9), 11, NAMES), None);
        assert_eq!(step_to_grow(&steps, ItemId(9), 10, [3, 2, 0, 0]), None);
    }

    #[test]
    fn a_suppressed_failed_or_other_sketch_step_does_not_grow() {
        let shown = quiet("show_hide", json!({"items": [2]}));
        let with = |step| grows(&[step, shown.clone()]);
        assert_eq!(with(HistoryStep { suppressed: true, ..sketch_step(10) }), None);
        assert_eq!(with(HistoryStep { error: Some("no".into()), ..sketch_step(10) }), None);
        assert_eq!(with(HistoryStep { sketch: Some(ItemId(2)), ..sketch_step(10) }), None);
    }
}
