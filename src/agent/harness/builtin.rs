//! This is the actual starting policy, also exported as $KEA_HARNESS/main.rs.
//! Edit decide, add Rust modules as needed, then test on synthetic states.
pub mod runtime;

use runtime::{Frame, Plan};

pub fn decide(_goal: &str, frame: &Frame) -> Plan {
    let mut plan = Plan::default();
    if frame.review {
        // The reviewer asked to continue. Pause a loop with no new evidence.
        plan.pause = frame.repeated || frame.idle >= 2;
    } else {
        // Keep all working items and tools by default. On overflow summarize
        // the oldest quarter of the working set before trying again.
        plan.compact = runtime::BASE_COMPACTION;
    }
    plan
}

// Kea calls decide directly until a tested revision replaces this source.
// Compiled revisions run as separate offline programs.
#[allow(dead_code)]
fn main() {
    runtime::run(decide);
}
