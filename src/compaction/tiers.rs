//! The arithmetic of a compaction by tiers: when a history
//! compacts, and where it is cut.
//!
//! A history stays as it is, and its prompt's prefix with it, while it fits
//! under `TRIGGER` of its ceiling. Past it, a summary stands for its oldest
//! messages and the latest are kept whole within `KEPT` of the ceiling: the
//! history grows again from there, as it is, up to the next tier. The rows of
//! its room a turn's context holds ([`WINDOW`]) tier it the same way: short
//! messages fill them long before their tokens fill the ceiling.

use super::WINDOW;

/// The share of the ceiling past which a history compacts.
pub(crate) const TRIGGER: f64 = 0.8;
/// The share of the ceiling the messages a compaction keeps whole may take,
/// with what their turns replay.
pub(crate) const KEPT: f64 = 0.3;
/// The fewest messages a compaction keeps whole.
pub(crate) const MIN_KEPT: usize = 4;
/// The share of the ceiling a summary's request may read.
const SUMMARY_READS: f64 = 0.5;

/// The tokens a history compacts under: the model's window, or the input
/// past which its price rises when that is smaller. None
/// without a known window: the agent keeps its window of messages.
pub(crate) fn ceiling(window: Option<u64>, long_context: Option<u64>) -> Option<u64> {
    let window = window.filter(|tokens| *tokens > 0)?;
    Some(
        long_context
            .filter(|tokens| *tokens > 0)
            .map_or(window, |price| window.min(price)),
    )
}

/// `ceiling * share`, in tokens.
fn share(ceiling: u64, share: f64) -> usize {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::cast_sign_loss,
        reason = "a share of a token count, cut toward zero"
    )]
    let tokens = (ceiling as f64 * share) as usize;
    tokens
}

/// Whether a request of `tokens` passes its ceiling's tier.
pub(crate) fn due(tokens: usize, ceiling: u64) -> bool {
    tokens > share(ceiling, TRIGGER)
}

/// The characters counted for a token of what a summary reads. Prose
/// takes about four; code, paths and identifiers, which fill a coding
/// conversation, closer to three. Counting three keeps a request of dense
/// text within its ceiling with the room [`SUMMARY_READS`] leaves.
const CHARS_PER_TOKEN: usize = 3;

/// The characters a summary's request under `ceiling` may read: what it
/// summarizes never overflows the model.
pub(crate) fn summary_chars(ceiling: u64) -> usize {
    share(ceiling, SUMMARY_READS).saturating_mul(CHARS_PER_TOKEN)
}

/// What a compaction under `ceiling` keeps whole.
pub(crate) fn kept_budget(ceiling: u64) -> usize {
    share(ceiling, KEPT)
}

/// The rows of its room a turn's context holds.
fn window() -> u64 {
    u64::try_from(WINDOW).unwrap_or(u64::MAX)
}

/// Whether a history that spans `rows` of its room passes the tier of the
/// rows a turn's context holds: past them, its oldest would leave the
/// agent's history with no summary standing for them.
pub(crate) fn rows_due(rows: u64) -> bool {
    rows > u64::try_from(share(window(), TRIGGER)).unwrap_or(u64::MAX)
}

/// The most rows of its room the events a compaction keeps whole span.
pub(crate) fn kept_rows() -> u64 {
    u64::try_from(share(window(), KEPT)).unwrap_or(u64::MAX)
}

/// What each event of `events`, `(index, tokens)` oldest first, costs with
/// what the turn replays of its agent's earlier turns, `replayed`: each piece
/// at its index (roomkit-ai's `TurnFootprint::replayed`), charged to the
/// latest event before it, which belongs to the piece's turn. A cut falls on
/// a turn's start, so that a turn's pieces stay with it, kept or summarized:
/// the kit charges them to the turn's answer, which comes to the same total.
/// A piece before every event replays with none and costs nothing.
pub(crate) fn costs(events: &[(u64, usize)], replayed: &[(u64, usize)]) -> Vec<usize> {
    let mut costs: Vec<usize> = events.iter().map(|(_, tokens)| *tokens).collect();
    for (index, tokens) in replayed {
        let before = events.partition_point(|(event, _)| event < index);
        if let Some(at) = before.checked_sub(1) {
            costs[at] += tokens;
        }
    }
    costs
}

/// Which of a history's events start a turn, oldest first, from which ones
/// its agent wrote and which ended a turn (an answer, which holds the
/// turn's record, whichever agent wrote it): a message the agent did not
/// write that follows an answer, or opens the history, while no turn of
/// the agent's own is known to run. A message steered into a running turn
/// follows a question, or the text the agent wrote beside its calls: it
/// opens no turn, and neither does what follows another agent's answer
/// while the agent's own turn runs. Only the agent's messages tell that
/// its turn runs: one that left no record of its end keeps what follows
/// in one turn until the agent answers again, and one that only made
/// calls so far is not known to run.
pub(crate) fn turn_starts(written: &[bool], ended: &[bool], tools: &[bool]) -> Vec<bool> {
    let ended = |at: usize| ended.get(at).copied().unwrap_or(false);
    // The agent wrote since its latest answer: a turn of its own runs.
    let mut running = false;
    let mut starts = Vec::with_capacity(written.len());
    for (at, own) in written.iter().enumerate() {
        starts.push(
            !own && !running && (at == 0 || ended(at - 1) || tools.get(at - 1) == Some(&true)),
        );
        if *own {
            running = !ended(at);
        }
        if tools.get(at) == Some(&true) {
            running = false;
        }
    }
    starts
}

/// The tokens a turn's request takes as last measured: `last`, what the
/// provider reported of the agent's latest request, then what came since,
/// the answer that request wrote among it, `since`.
pub(crate) fn measured(last: Option<usize>, since: &[usize]) -> Option<usize> {
    last.map(|last| last + since.iter().sum::<usize>())
}

/// Where a compaction cuts a history whose events cost `costs`, oldest
/// first: the first of the latest events kept whole within `budget`, and
/// from `first` on, `MIN_KEPT` of them at least, moved to the next event
/// that `starts` a turn ([`turn_starts`]), so that a turn is kept or
/// summarized whole. 0 when nothing would be summarized.
pub(crate) fn cut(costs: &[usize], starts: &[bool], (budget, first): (usize, usize)) -> usize {
    let mut running = 0;
    let mut cut = 0;
    for (at, cost) in costs.iter().enumerate().rev() {
        if (running + cost > budget || at < first) && costs.len() - at > MIN_KEPT {
            cut = at + 1;
            break;
        }
        running += cost;
    }
    let turn = |at: &usize| starts.get(*at).copied().unwrap_or(false);
    if cut == 0 {
        if running > budget || first > 0 {
            return (1..costs.len()).rev().find(turn).unwrap_or(0);
        }
        return 0;
    }
    (cut..costs.len())
        .find(turn)
        .or_else(|| (1..cut).rev().find(turn))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ceiling_is_the_window_or_the_price_s_threshold_below_it() {
        assert_eq!(ceiling(None, Some(272_000)), None);
        assert_eq!(ceiling(Some(0), None), None);
        assert_eq!(ceiling(Some(131_072), None), Some(131_072));
        assert_eq!(ceiling(Some(1_050_000), Some(272_000)), Some(272_000));
        assert_eq!(ceiling(Some(128_000), Some(272_000)), Some(128_000));
        assert!(!due(80_000, 100_000) && due(80_001, 100_000));
        assert_eq!(kept_budget(100_000), 30_000);
        assert_eq!(summary_chars(100_000), 150_000);
    }

    #[test]
    fn what_a_turn_replays_is_charged_to_the_event_before_it() {
        let events = [(10, 5), (20, 7), (30, 1)];
        // A round at 25 follows the event at 20; one at 5 comes before all.
        let replayed = [(5, 100), (25, 40), (31, 2), (21, 3)];
        assert_eq!(costs(&events, &replayed), vec![5, 50, 3]);
        assert_eq!(costs(&[], &replayed), Vec::<usize>::new());
    }

    #[test]
    fn a_turn_starts_with_the_first_message_after_an_answer() {
        // A question, its answer; a question, a message steered in, the
        // agent's text beside its calls, another steered in, the answer; a
        // question.
        let written = [false, true, false, false, true, false, true, false];
        let ended = [false, true, false, false, false, false, true, false];
        assert_eq!(
            turn_starts(&written, &ended, &[]),
            vec![true, false, true, false, false, false, false, true]
        );
        assert_eq!(
            turn_starts(&[true, false], &[true, false], &[]),
            vec![false, true]
        );
        assert_eq!(
            turn_starts(&[true, false], &[false, false], &[]),
            vec![false, false]
        );
        assert_eq!(
            turn_starts(&[false, true, false], &[false; 3], &[false, true, false]),
            [true, false, true]
        );
        assert!(turn_starts(&[], &[], &[]).is_empty());
    }

    /// A conversation another agent answered in holds as many turns for
    /// the agent that takes it over, which can then compact it; another
    /// agent's answer while its own turn runs cuts that turn nowhere.
    #[test]
    fn another_agent_s_answers_end_turns_too() {
        // Two turns another agent answered, then this agent's first.
        let written = [false, false, false, false, false, true];
        let ended = [false, true, false, true, false, true];
        assert_eq!(
            turn_starts(&written, &ended, &[]),
            vec![true, false, true, false, true, false]
        );
        // A question, this agent's calls, another agent's answer and a
        // message meanwhile, then its answer.
        let written = [false, true, false, false, true];
        let ended = [false, false, true, false, true];
        assert_eq!(
            turn_starts(&written, &ended, &[]),
            vec![true, false, false, false, false]
        );
    }

    #[test]
    fn the_last_request_measured_counts_what_came_since() {
        assert_eq!(measured(Some(50_000), &[4_000, 10]), Some(54_010));
        assert_eq!(measured(None, &[4_000]), None);
    }

    #[test]
    fn a_cut_keeps_the_latest_within_the_budget_and_whole_turns() {
        assert_eq!(cut(&[900, 3, 900], &[true, false, true], (800, 0)), 2);
        let costs = [10; 10];
        let every = [true; 10];
        // 40 tokens keep the last four.
        assert_eq!(cut(&costs, &every, (40, 0)), 6);
        // Never fewer than MIN_KEPT, nothing to summarize when all fit.
        assert_eq!(cut(&costs, &every, (5, 0)), 6);
        assert_eq!(cut(&costs, &every, (100, 0)), 0);
        // The cut moves on to the next event that starts a turn...
        let turns = [
            true, false, true, false, true, false, true, false, true, false,
        ];
        assert_eq!(cut(&costs, &turns, (50, 0)), 6);
        assert_eq!(cut(&costs, &turns, (40, 0)), 6);
        assert_eq!(cut(&costs, &turns, (30, 0)), 6);
        // ...or back to the one before when none follows.
        let late = [
            true, false, false, true, false, false, false, false, false, false,
        ];
        assert_eq!(cut(&costs, &late, (40, 0)), 3);
        assert_eq!(cut(&costs, &[false; 10], (40, 0)), 0);
        // Nothing before `first` is kept whole, whatever the budget allows.
        assert_eq!(cut(&costs, &every, (100, 7)), 6);
        assert_eq!(cut(&costs, &turns, (100, 5)), 6);
    }

    #[test]
    fn the_rows_a_context_holds_tier_a_history_too() {
        assert!(!rows_due(1_600) && rows_due(1_601));
        assert_eq!(kept_rows(), 600);
    }
}
