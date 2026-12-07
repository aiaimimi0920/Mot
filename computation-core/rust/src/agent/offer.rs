//! One local proposal, not a Hub approval. Owned by exactly one Session.
use crate::{context::DecisionBoard, id, Result};

pub(super) struct Offer {
    pub ticket: String,
    pub board: DecisionBoard,
    pub choice: String,
}

impl Offer {
    pub fn reconcile(slot: &mut Option<Self>, board: &DecisionBoard) {
        if slot.as_ref().is_some_and(|p| p.board != *board) {
            *slot = None;
        }
    }

    // Called after reconcile against the current board. Repeated polls of the
    // same proposal neither allocate a fresh snapshot nor rotate the ticket.
    pub fn issue<'a>(
        slot: &'a mut Option<Self>,
        board: &DecisionBoard,
        choice: &str,
    ) -> Result<&'a str> {
        if slot.as_ref().is_none_or(|old| old.choice != choice) {
            *slot = Some(Self {
                ticket: id()?,
                board: board.clone(),
                choice: choice.into(),
            });
        }
        Ok(&slot.as_ref().expect("issued offer").ticket)
    }
}
