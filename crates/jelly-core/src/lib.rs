//! Layout and motion logic for Jelly. No graphics, no Wayland, no I/O.

pub mod activity;
pub mod blob;
pub mod caps;
pub mod centre;
pub mod config;
pub mod desktop;
pub mod dwindle;
pub mod feel;
pub mod geom;
pub mod goo;
pub mod ipc;
pub mod loopwall;
pub mod night;
pub mod outputs;
pub mod parts;
pub mod session;
pub mod spring;
pub mod stack;
pub mod stage;
pub mod swipe;
pub mod theme;
pub mod timer;
pub mod typing;

/// pam_faillock's "(10 minutes left to unlock)", said plainly, for the lock
/// screen and the password dialog.
pub fn locked_out(said: &str) -> Option<String> {
    let (before, _) = said.split_once(" minutes left to unlock")?;
    let minutes: u32 = before.rsplit(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
    Some(format!("Too many wrong passwords. Try again in {minutes} min."))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_locked_account_says_how_long() {
        let said = super::locked_out("(10 minutes left to unlock)");
        assert_eq!(said.as_deref(), Some("Too many wrong passwords. Try again in 10 min."));
        assert_eq!(super::locked_out("Authentication failure"), None);
    }
}
