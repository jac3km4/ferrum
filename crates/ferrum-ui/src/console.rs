//! Toggleable developer console state: input, history, and output ring buffer.
//!
//! Command parsing and execution live in Luau (`scripts/ui/console.luau`), so this
//! widget forwards raw command strings to gameplay policy.

use bevy_ecs::prelude::Resource;

use crate::model::UiAction;

const MAX_OUTPUT_LINES: usize = 128;

/// State of the in-game developer console (Luau REPL and engine diagnostics).
#[derive(Resource, Clone, Debug, Default)]
pub struct ConsoleState {
    pub open: bool,
    pub input: String,
    pub history: Vec<String>,
    pub history_cursor: Option<usize>,
    pub output_lines: Vec<String>,
    /// Suppresses the keypress text event that opens the console on the same frame.
    pub skip_next_text_input: bool,
}

impl ConsoleState {
    /// Toggles console visibility.
    pub fn toggle(&mut self) {
        self.open = !self.open;
    }

    /// Appends a line to the console output ring buffer.
    pub fn push_output(&mut self, line: impl Into<String>) {
        self.output_lines.push(line.into());
        if self.output_lines.len() > MAX_OUTPUT_LINES {
            let excess = self.output_lines.len() - MAX_OUTPUT_LINES;
            self.output_lines.drain(0..excess);
        }
    }

    /// Navigates backward through submitted command history.
    pub fn history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let next = match self.history_cursor {
            None => self.history.len() - 1,
            Some(0) => 0,
            Some(idx) => idx - 1,
        };
        self.history_cursor = Some(next);
        self.input = self.history[next].clone();
    }

    /// Navigates forward through submitted command history.
    pub fn history_next(&mut self) {
        let Some(idx) = self.history_cursor else {
            return;
        };
        if idx + 1 >= self.history.len() {
            self.history_cursor = None;
            self.input.clear();
        } else {
            self.history_cursor = Some(idx + 1);
            self.input = self.history[idx + 1].clone();
        }
    }

    /// Submits the current input buffer, records history, and returns the raw command action.
    pub fn submit(&mut self) -> Option<UiAction> {
        let trimmed = self.input.trim().to_owned();
        self.input.clear();
        self.history_cursor = None;
        if trimmed.is_empty() {
            return None;
        }

        self.history.push(trimmed.clone());
        self.push_output(format!("> {trimmed}"));
        Some(UiAction::ConsoleCommand(trimmed))
    }
}
