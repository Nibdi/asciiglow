//! Apps that asked over D-Bus (org.freedesktop.ScreenSaver.Inhibit) to keep
//! the screensaver away, tracked by the cookie the screensaver service hands
//! back. Some apps (gamemoded) call Inhibit and UnInhibit from different bus
//! connections, so only the cookie ties the two together.

use std::collections::HashMap;

#[derive(Default)]
pub struct Inhibitors {
    /// (caller, call serial) -> app: Inhibit calls whose reply is not seen yet.
    pending: HashMap<(String, u64), String>,
    /// cookie -> (caller, app)
    granted: HashMap<u32, (String, String)>,
}

impl Inhibitors {
    /// An Inhibit call; it counts at once, before its reply arrives.
    pub fn inhibit(&mut self, sender: &str, serial: u64, app: &str) {
        self.pending.insert((sender.to_string(), serial), app.to_string());
    }

    /// The reply to a call from `dest`: `cookie` for a granted Inhibit, `None`
    /// for an error or an empty reply. Replies to other calls are ignored.
    pub fn reply(&mut self, dest: &str, reply_serial: u64, cookie: Option<u32>) {
        if let Some(app) = self.pending.remove(&(dest.to_string(), reply_serial))
            && let Some(cookie) = cookie
        {
            self.granted.insert(cookie, (dest.to_string(), app));
        }
    }

    /// UnInhibit, from any sender: the cookie says which inhibit ends.
    pub fn uninhibit(&mut self, cookie: u32) {
        self.granted.remove(&cookie);
    }

    /// The caller left the bus (exited or crashed): forget all its inhibits.
    pub fn name_lost(&mut self, name: &str) {
        self.pending.retain(|(sender, _), _| sender != name);
        self.granted.retain(|_, (sender, _)| sender != name);
    }

    pub fn active(&self) -> bool {
        !self.pending.is_empty() || !self.granted.is_empty()
    }

    pub fn apps(&self) -> Vec<String> {
        let mut v: Vec<String> = self.pending.values().chain(self.granted.values().map(|e| &e.1)).cloned().collect();
        v.sort();
        v.dedup();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_inactive() {
        assert!(!Inhibitors::default().active());
    }

    #[test]
    fn inhibit_then_uninhibit() {
        let mut i = Inhibitors::default();
        i.inhibit(":1.5", 2, "firefox");
        assert!(i.active());
        assert_eq!(i.apps(), vec!["firefox".to_string()]);
        i.reply(":1.5", 2, Some(7));
        assert!(i.active());
        i.uninhibit(7);
        assert!(!i.active());
    }

    #[test]
    fn uninhibit_from_another_connection() {
        // gamemoded: Inhibit from one connection, UnInhibit from another,
        // and both connections stay open.
        let mut i = Inhibitors::default();
        i.inhibit(":1.647", 2, "com.feralinteractive.GameMode");
        i.reply(":1.647", 2, Some(18));
        i.reply(":1.648", 2, None); // the UnInhibit call's own empty reply
        assert!(i.active());
        i.uninhibit(18);
        assert!(!i.active());
    }

    #[test]
    fn each_cookie_counts() {
        let mut i = Inhibitors::default();
        i.inhibit(":1.5", 2, "steam");
        i.reply(":1.5", 2, Some(1));
        i.inhibit(":1.5", 3, "steam");
        i.reply(":1.5", 3, Some(2));
        i.uninhibit(1);
        assert!(i.active());
        i.uninhibit(2);
        assert!(!i.active());
    }

    #[test]
    fn refused_inhibit_ends() {
        let mut i = Inhibitors::default();
        i.inhibit(":1.5", 2, "app");
        i.reply(":1.5", 2, None);
        assert!(!i.active());
    }

    #[test]
    fn name_lost_clears_sender() {
        let mut i = Inhibitors::default();
        i.inhibit(":1.5", 2, "game");
        i.reply(":1.5", 2, Some(1));
        i.inhibit(":1.5", 3, "game");
        i.name_lost(":1.5");
        assert!(!i.active());
    }

    #[test]
    fn uninhibit_unknown_is_harmless() {
        let mut i = Inhibitors::default();
        i.uninhibit(9);
        i.name_lost(":1.9");
        i.reply(":1.9", 4, Some(3));
        assert!(!i.active());
    }
}
