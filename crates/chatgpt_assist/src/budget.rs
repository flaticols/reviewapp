use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::AssistError;

/// Which calls may use the last of the budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    /// Work the app starts on its own, such as triage. Stops while a fifth of the
    /// budget is left, so asking for something still works.
    Background,
    /// Something the reviewer asked for just now.
    OnDemand,
}

/// Where the budget stands, for display and to save across restarts.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BudgetSnapshot {
    /// Days since the Unix epoch, in UTC.
    pub day: u64,
    /// Calls counted today.
    pub used: u32,
    /// Calls allowed a day.
    pub cap: u32,
    /// Why calls are paused, after the plan's usage limit.
    pub paused: Option<String>,
}

/// A daily cap on ChatGPT calls, shared by every thread that asks.
#[derive(Debug)]
pub struct Budget {
    state: Mutex<BudgetSnapshot>,
}

fn today() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() / 86_400)
        .unwrap_or_default()
}

impl Budget {
    /// A fresh budget of `cap` calls a day.
    pub fn new(cap: u32) -> Self {
        Self::restore(BudgetSnapshot {
            day: today(),
            used: 0,
            cap,
            paused: None,
        })
    }

    /// The budget as saved; a saved count from an earlier day starts over.
    pub fn restore(snapshot: BudgetSnapshot) -> Self {
        Self {
            state: Mutex::new(snapshot),
        }
    }

    /// Where it stands now.
    pub fn snapshot(&self) -> BudgetSnapshot {
        let mut state = self.state.lock().expect("budget lock");
        roll(&mut state);
        state.clone()
    }

    /// Changes the daily cap.
    pub fn set_cap(&self, cap: u32) {
        self.state.lock().expect("budget lock").cap = cap;
    }

    /// Counts one call, or says why it may not happen.
    pub fn take(&self, priority: Priority) -> Result<(), AssistError> {
        let mut state = self.state.lock().expect("budget lock");
        roll(&mut state);
        if let Some(why) = &state.paused {
            return Err(AssistError::Paused(why.clone()));
        }
        let limit = match priority {
            Priority::OnDemand => state.cap,
            Priority::Background => state.cap - state.cap / 5,
        };
        if state.used >= limit {
            return Err(AssistError::OverBudget);
        }
        state.used += 1;
        Ok(())
    }

    /// Stops every call after the plan's usage limit, until [`Self::resume`]. OpenAI
    /// gives no reset time, so none is guessed.
    pub fn pause(&self, why: String) {
        self.state.lock().expect("budget lock").paused = Some(why);
    }

    /// Lets calls go out again.
    pub fn resume(&self) {
        self.state.lock().expect("budget lock").paused = None;
    }
}

fn roll(state: &mut BudgetSnapshot) {
    let day = today();
    if state.day != day {
        state.day = day;
        state.used = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_work_leaves_a_fifth_for_the_reviewer() {
        let budget = Budget::new(10);
        for _ in 0..8 {
            budget.take(Priority::Background).unwrap();
        }
        assert_eq!(
            budget.take(Priority::Background),
            Err(AssistError::OverBudget)
        );
        budget.take(Priority::OnDemand).unwrap();
        budget.take(Priority::OnDemand).unwrap();
        assert_eq!(
            budget.take(Priority::OnDemand),
            Err(AssistError::OverBudget)
        );
        assert_eq!(budget.snapshot().used, 10);
    }

    #[test]
    fn a_usage_limit_pauses_until_resumed_and_a_new_day_starts_over() {
        let budget = Budget::restore(BudgetSnapshot {
            day: 1,
            used: 9,
            cap: 10,
            paused: None,
        });
        assert_eq!(
            budget.snapshot().used,
            0,
            "yesterday's count doesn't carry over"
        );
        budget.pause("Usage limit reached".into());
        assert!(matches!(
            budget.take(Priority::OnDemand),
            Err(AssistError::Paused(_))
        ));
        budget.resume();
        budget.take(Priority::OnDemand).unwrap();
    }
}
