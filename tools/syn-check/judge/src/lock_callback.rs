//! Pure state machine judging callback or drop operations performed while holding a lock guard.

/// Lowered lock-lifecycle event in execution order within a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockEvent {
  /// Acquires a lock guard (`lock()`, `read()`, `write()`).
  AcquireLock,
  /// Explicitly releases a lock guard (`drop(guard)` or end of nested scope).
  ReleaseLock,
  /// Invokes an external callback / closure / trait method while potentially holding a lock.
  InvokeCallback,
  /// Drops an arbitrary non-guard value that may run user `Drop` logic.
  DropArbitraryValue,
}

/// Reason a lowered lock event sequence was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockViolationKind {
  /// Callback was invoked while a lock guard was still live.
  CallbackUnderLock,
  /// Arbitrary value drop occurred while a lock guard was still live.
  DropUnderLock,
}

/// Finding returned by `judge_lock_sequence`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockFinding {
  /// Zero-based index of the violating event.
  pub event_index: usize,
  /// Kind of lock-discipline violation.
  pub kind: LockViolationKind,
}

/// Scans lowered lock events using an explicit index `while` loop and returns the first violation.
pub fn judge_lock_sequence(events: &[LockEvent]) -> Option<LockFinding> {
  let mut held_locks: u32 = 0;
  let mut idx: usize = 0;
  while idx < events.len() {
    match events[idx] {
      | LockEvent::AcquireLock => {
        held_locks = held_locks.saturating_add(1);
      },
      | LockEvent::ReleaseLock => {
        held_locks = held_locks.saturating_sub(1);
      },
      | LockEvent::InvokeCallback => {
        if held_locks > 0 {
          return Some(LockFinding { event_index: idx, kind: LockViolationKind::CallbackUnderLock });
        }
      },
      | LockEvent::DropArbitraryValue => {
        if held_locks > 0 {
          return Some(LockFinding { event_index: idx, kind: LockViolationKind::DropUnderLock });
        }
      },
    }
    idx += 1;
  }
  None
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn detects_callback_and_drop_under_lock() {
    let cb = [LockEvent::AcquireLock, LockEvent::InvokeCallback, LockEvent::ReleaseLock];
    assert_eq!(
      judge_lock_sequence(&cb),
      Some(LockFinding { event_index: 1, kind: LockViolationKind::CallbackUnderLock })
    );

    let dr = [LockEvent::AcquireLock, LockEvent::DropArbitraryValue, LockEvent::ReleaseLock];
    assert_eq!(judge_lock_sequence(&dr), Some(LockFinding { event_index: 1, kind: LockViolationKind::DropUnderLock }));
  }

  #[test]
  fn allows_callback_and_drop_after_lock_release() {
    let safe =
      [LockEvent::AcquireLock, LockEvent::ReleaseLock, LockEvent::InvokeCallback, LockEvent::DropArbitraryValue];
    assert_eq!(judge_lock_sequence(&safe), None);
  }
}
