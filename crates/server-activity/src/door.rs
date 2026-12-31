//! Checks the join tokens matchmaking hands out (07b §7, FATE-60).

use std::sync::Arc;

use ed25519_dalek::{Signature, VerifyingKey};
use fate_meta::{SignedToken, signing, wire};

use crate::session::{Pass, Token};

/// Why a join token is not good here.
#[derive(Copy, Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BadToken {
    /// Not a token at all.
    #[error("not a join token")]
    Garbled,
    /// The orchestrator did not sign it.
    #[error("not signed by this server's orchestrator")]
    Forged,
    /// It is for another match.
    #[error("for another match")]
    WrongMatch,
}

/// The check at the door of one match. It needs no lock and no connection to
/// the meta store, so the transport can run it off the simulation thread.
#[derive(Clone, Debug)]
pub struct Door {
    match_id: u64,
    key: VerifyingKey,
    teams: bool,
}

impl Door {
    /// The door of `match_id`, for tokens signed with the orchestrator's
    /// public `key`. `teams`: players sit with the team in their token.
    pub fn new(match_id: u64, key: &[u8; 32], teams: bool) -> Result<Self, BadToken> {
        Ok(Self {
            match_id,
            key: VerifyingKey::from_bytes(key).map_err(|_| BadToken::Forged)?,
            teams,
        })
    }

    /// What the token in `bytes` lets its bearer do at `now_ms`, the wall
    /// clock. An expired one still gets its player their own slot back, which
    /// only the sessions can tell, so it passes as not fresh.
    pub fn check(&self, bytes: &[u8], now_ms: u64) -> Result<Pass, BadToken> {
        let SignedToken { token, auth } = wire::decode(bytes).map_err(|_| BadToken::Garbled)?;
        let signature = Signature::from_slice(&auth.signature).map_err(|_| BadToken::Forged)?;
        self.key
            .verify_strict(&signing::join_token(&token), &signature)
            .map_err(|_| BadToken::Forged)?;
        if token.match_id != self.match_id {
            return Err(BadToken::WrongMatch);
        }
        Ok(Pass {
            token: Token(token.account),
            vehicle: Some(token.vehicle),
            brought: token.brought.map(Arc::new),
            team: self.teams.then_some(token.team),
            fresh: now_ms <= token.exp_ms,
        })
    }
}

#[cfg(test)]
mod tests {
    use ed25519_dalek::{Signer, SigningKey};
    use fate_meta::{JoinToken, ServerAuth};

    use super::*;

    fn signed(key: &SigningKey, token: JoinToken) -> Vec<u8> {
        let signature = key.sign(&signing::join_token(&token)).to_bytes().to_vec();
        wire::encode(&SignedToken {
            token,
            auth: ServerAuth {
                server_id: 3,
                signature,
            },
        })
    }

    #[test]
    fn only_this_matchs_signed_tokens_open_the_door() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let door = Door::new(5, &key.verifying_key().to_bytes(), true).expect("a key");
        let token = JoinToken {
            match_id: 5,
            account: 42,
            vehicle: 9,
            team: 1,
            exp_ms: 60_000,
            brought: None,
        };
        let good = signed(&key, token.clone());
        let pass = Pass {
            token: Token(42),
            vehicle: Some(9),
            brought: None,
            team: Some(1),
            fresh: true,
        };
        assert_eq!(door.check(&good, 60_000), Ok(pass.clone()));
        let late = Pass {
            fresh: false,
            ..pass
        };
        assert_eq!(door.check(&good, 60_001), Ok(late));

        assert_eq!(door.check(&good[..8], 0), Err(BadToken::Garbled));
        let other = signed(&SigningKey::from_bytes(&[8; 32]), token.clone());
        assert_eq!(door.check(&other, 0), Err(BadToken::Forged));
        let mut edited: SignedToken = wire::decode(&good).expect("decodes");
        edited.token.account = 43;
        let edited = wire::encode(&edited);
        assert_eq!(door.check(&edited, 0), Err(BadToken::Forged));
        let elsewhere = signed(
            &key,
            JoinToken {
                match_id: 6,
                ..token
            },
        );
        assert_eq!(door.check(&elsewhere, 0), Err(BadToken::WrongMatch));
    }
}
