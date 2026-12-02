//! Exclusive access to a conversation's compaction state during removal.
use super::{Compactions, runs::Reservation};
use tokio::sync::OwnedMutexGuard;

pub(crate) struct Removal<'a> {
    compactions: &'a Compactions,
    room: &'a str,
    _lock: OwnedMutexGuard<()>,
    _reservation: Reservation,
}

impl Compactions {
    pub(crate) async fn removal<'a>(&'a self, room: &'a str) -> Result<Removal<'a>, &'static str> {
        let mut changes = self.subscribe();
        let reservation = self
            .runs
            .reserve_removal(room)
            .ok_or("This conversation is busy. Wait for it to finish before deleting it.")?;
        // A scheduled task may not have acquired the room lock yet. Drain
        // those tasks before taking it, with admission closed until Drop.
        while self.compacting(room) {
            changes
                .changed()
                .await
                .map_err(|_| "Compaction service closed")?;
        }
        Ok(Removal {
            compactions: self,
            room,
            _lock: self.hold(room).await,
            _reservation: reservation,
        })
    }
}

impl Removal<'_> {
    pub(crate) fn erase(&self) -> std::io::Result<()> {
        let c = self.compactions;
        c.store.erase(self.room)?;
        c.asked.forget_room(self.room);
        c.bounds.forget_room(self.room);
        c.runs.forget_room(self.room);
        c.journal.forget_room(self.room);
        crate::sync::lock(&c.snapshots).retain(|(room, _), _| room != self.room);
        crate::sync::lock(&c.notices).remove(self.room);
        c.changes.send_replace(());
        Ok(())
    }
}
