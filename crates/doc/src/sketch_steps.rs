//! Which History step a sketch command belongs to.

use crate::{HistoryStep, ItemId, LogEntry};

/// The sketch step, behind trailing quiet steps (such as Show/Hide), that a command on `sketch` grows. `ids` and
/// `counters` are the document's next id and name counters after the command ran. Both must still be the last quiet
/// step's, so the command made nothing: a rebuild runs it before the quiet steps, so item ids would change.
/// A step without entries never grows: it can't be replayed, and a command in it would hide that from a rebuild.
pub fn step_to_grow(steps: &[HistoryStep], sketch: ItemId, ids: u64, counters: [u32; 4]) -> Option<usize> {
    steps.last().filter(|s| s.quiet && s.ids == ids && s.counters == Some(counters))?;
    let index = steps.iter().rposition(|s| !s.quiet)?;
    let step = &steps[index];
    let grows =
        step.kind == "sketch" && step.sketch == Some(sketch) && !step.entries.is_empty() && !step.suppressed && step.error.is_none();
    grows.then_some(index)
}

/// Joins the steps of a sketch that only quiet steps split, by the rule of [`step_to_grow`]. `joins` says whether a
/// command changes that sketch and nothing else. Steps that were renamed, grouped apart or reordered stay as they are.
/// So does one without entries: joined, it would be gone without a trace.
pub fn join_split_sketches(steps: &mut Vec<HistoryStep>, joins: impl Fn(&LogEntry, ItemId) -> bool) {
    let in_place = |s: &HistoryStep| s.first_id == 0 && s.first_counters.is_none();
    for step in std::mem::take(steps) {
        let grown = step
            .sketch
            .filter(|_| step.kind == "sketch" && !step.suppressed && step.error.is_none() && in_place(&step))
            .filter(|sketch| !step.entries.is_empty() && step.entries.iter().all(|e| joins(e, *sketch)))
            .and_then(|sketch| step_to_grow(steps, sketch, step.ids, step.counters?))
            .filter(|i| steps[*i].label == step.label && steps[*i].group == step.group && in_place(&steps[*i]));
        match grown {
            Some(i) => steps[i].entries.extend(step.entries),
            None => steps.push(step),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{join_split_sketches, step_to_grow};
    use crate::{HistoryStep, ItemId, LogEntry, StepGroup};

    const NAMES: [u32; 4] = [2, 2, 0, 0];

    fn entry(command: &str, params: serde_json::Value) -> LogEntry {
        LogEntry { command: command.into(), params, selection: Vec::new(), active_sketch: None, refs: Vec::new(), areas: Vec::new() }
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

    #[test]
    fn a_split_sketch_is_joined_into_its_first_step() {
        let shown = quiet("show_hide", json!({"items": [2]}));
        let part = |n: u32| HistoryStep { entries: vec![entry("circle", json!({"radius": n}))], ..sketch_step(10) };
        let mut steps = vec![part(1), shown.clone(), part(2), shown.clone(), part(3)];
        join_split_sketches(&mut steps, |_, _| true);
        let entries = [part(1), part(2), part(3)].into_iter().flat_map(|s| s.entries).collect();
        assert_eq!(steps, [HistoryStep { entries, ..sketch_step(10) }, shown.clone(), shown]);
    }

    #[test]
    fn steps_that_differ_or_were_moved_stay_split() {
        let shown = quiet("show_hide", json!({"items": [2]}));
        let group = StepGroup { id: 1, name: "G".into() };
        for second in [
            HistoryStep { label: "Renamed".into(), ..sketch_step(10) },
            HistoryStep { group: Some(group), ..sketch_step(10) },
            HistoryStep { suppressed: true, ..sketch_step(10) },
            HistoryStep { error: Some("no".into()), ..sketch_step(10) },
            HistoryStep { first_id: 4, ..sketch_step(10) },
            HistoryStep { first_counters: Some(NAMES), ..sketch_step(10) },
            HistoryStep { counters: None, ..sketch_step(10) },
            sketch_step(11),
        ] {
            let mut steps = vec![sketch_step(10), shown.clone(), second];
            let before = steps.clone();
            join_split_sketches(&mut steps, |_, _| true);
            assert_eq!(steps, before);
        }
        let mut moved = vec![HistoryStep { first_id: 4, ..sketch_step(10) }, shown, sketch_step(10)];
        join_split_sketches(&mut moved, |_, _| true);
        assert_eq!(moved.len(), 3);
    }

    #[test]
    fn a_step_without_commands_neither_grows_nor_joins() {
        let shown = quiet("show_hide", json!({"items": [2]}));
        let old = HistoryStep { entries: Vec::new(), ..sketch_step(10) };
        assert_eq!(grows(&[old.clone(), shown.clone()]), None);
        for (first, second) in [(old.clone(), sketch_step(10)), (sketch_step(10), old)] {
            let mut steps = vec![first, shown.clone(), second];
            let before = steps.clone();
            join_split_sketches(&mut steps, |_, _| true);
            assert_eq!(steps, before);
        }
    }

    #[test]
    fn a_step_with_a_command_that_may_not_join_stays_split() {
        let entries = vec![entry("circle", json!({})), entry("delete", json!({"items": [2]}))];
        let second = HistoryStep { entries, ..sketch_step(10) };
        let mut steps = vec![sketch_step(10), quiet("rename", json!({"item": 2})), second];
        let before = steps.clone();
        join_split_sketches(&mut steps, |e, sketch| sketch == ItemId(9) && e.command != "delete");
        assert_eq!(steps, before);
    }
}
