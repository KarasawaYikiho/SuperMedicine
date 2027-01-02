//! A key belongs to one live renderer. No serialization, debug formatting or
//! request queue. A late reply cannot revoke a newer authorization.
use super::{LOCKED, VERIFY};
#[path = "../../../shared/access_token.rs"]
mod syntax;

#[derive(Default)]
enum Phase {
    #[default]
    Local,
    Locked,
    Checking(String),
    Active(String),
    SigningOut,
}

#[derive(Default)]
pub(super) struct Session {
    phase: Phase,
    pub revision: u64,
    pub mounted: bool,
}

impl Session {
    fn replace(&mut self, phase: Phase) {
        self.revision = self.revision.wrapping_add(1);
        self.phase = phase;
    }

    pub fn lock(&mut self) {
        self.replace(Phase::Locked);
    }
    pub fn locked(&self) -> bool {
        matches!(self.phase, Phase::Locked)
    }
    pub fn begin(&mut self, key: String) -> bool {
        if !self.locked() || !syntax::valid(key.as_bytes()) {
            return false;
        }
        self.replace(Phase::Checking(key));
        true
    }
    pub fn finish(&mut self, revision: u64, verified: bool) -> bool {
        if self.revision != revision {
            return false;
        }
        let Phase::Checking(key) = &mut self.phase else {
            return false;
        };
        let next = if verified {
            Phase::Active(std::mem::take(key))
        } else {
            Phase::Locked
        };
        self.replace(next);
        true
    }
    pub fn signing_out(&self) -> bool {
        matches!(self.phase, Phase::SigningOut)
    }
    pub fn logout(&mut self) {
        self.replace(Phase::SigningOut);
    }
    pub fn key(&self, method: &str, path: &str) -> Result<Option<&str>, &'static str> {
        match &self.phase {
            Phase::Local => Ok(None),
            Phase::Checking(key) if method == "GET" && path == VERIFY => Ok(Some(key)),
            Phase::Active(key) => Ok(Some(key)),
            _ => Err(LOCKED),
        }
    }
    pub fn expire(&mut self, revision: u64) -> bool {
        if self.revision != revision || !matches!(self.phase, Phase::Active(_)) {
            return false;
        }
        self.lock();
        true
    }
    pub fn protected(&self) -> bool {
        !matches!(self.phase, Phase::Local)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_access_probe_can_use_a_pending_key() {
        let mut session = Session::default();
        assert!(matches!(session.key("POST", "/api/v1/chat"), Ok(None)));
        session.lock();
        assert!(session.key("GET", VERIFY).is_err());
        assert!(session.begin("a".repeat(32)));
        assert!(!session.begin("b".repeat(32)));
        assert!(matches!(session.key("GET", VERIFY), Ok(Some(_))));
        for (method, path) in [
            ("POST", VERIFY),
            ("GET", "/api/v1/status"),
            ("POST", "/api/v1/chat"),
        ] {
            assert!(session.key(method, path).is_err());
        }
        assert!(session.finish(session.revision, false));
        assert!(session.key("GET", VERIFY).is_err());
    }

    #[test]
    fn stale_responses_cannot_revive_or_revoke_a_session() {
        let mut session = Session::default();
        session.lock();
        assert!(session.begin("a".repeat(32)));
        assert!(session.finish(session.revision, true));
        let first = session.revision;
        assert!(session.expire(first));
        assert!(session.key("POST", "/api/v1/chat").is_err());
        assert!(session.begin("b".repeat(32)));
        let probe = session.revision;
        assert!(!session.expire(first));
        assert!(session.finish(probe, true));
        assert!(!session.expire(first));
        assert!(matches!(session.key("POST", "/api/v1/chat"), Ok(Some(_))));
        session.logout();
        assert!(!session.finish(probe, true));
        assert!(session.key("GET", VERIFY).is_err());
    }
}
