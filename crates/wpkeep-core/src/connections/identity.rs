use url::Url;

use crate::contracts::{IdentityStrength, InstallationIdentity};

/// Compares an installation with the one on record. Returns the record to
/// keep, or nothing when the two are different installations.
pub(super) fn reconcile(
    known: Option<&InstallationIdentity>,
    found: InstallationIdentity,
) -> Option<InstallationIdentity> {
    let Some(known) = known else {
        return Some(found);
    };
    match (known.strength, found.strength) {
        // Seeing files at a path proves little, except that settings with
        // another database belong to another site.
        _ if !agree(known.database_hash.as_ref(), found.database_hash.as_ref()) => None,
        (IdentityStrength::PathOnly, IdentityStrength::Verified) => Some(found),
        (IdentityStrength::PathOnly, IdentityStrength::PathOnly) => Some(InstallationIdentity {
            database_hash: found.database_hash.or(known.database_hash.clone()),
            ..known.clone()
        }),
        (_, IdentityStrength::PathOnly) => Some(known.clone()),
        (IdentityStrength::Verified, IdentityStrength::Verified) => {
            let same = is_same_site(known, &found)
                && agree(known.agent_id.as_ref(), found.agent_id.as_ref());
            same.then(|| InstallationIdentity {
                home_url: known.home_url.clone(),
                database_hash: known.database_hash.clone().or(found.database_hash),
                agent_id: known.agent_id.or(found.agent_id),
                strength: IdentityStrength::Verified,
            })
        }
    }
}

/// Whether both have the same address and database. For a new agent, whose
/// own ID can't be known yet.
#[must_use]
pub fn is_same_site(known: &InstallationIdentity, found: &InstallationIdentity) -> bool {
    same_address(&known.home_url, &found.home_url)
        && agree(known.database_hash.as_ref(), found.database_hash.as_ref())
}

/// A value that only one side knows proves nothing.
fn agree<T: PartialEq>(known: Option<&T>, found: Option<&T>) -> bool {
    known.is_none() || found.is_none() || known == found
}

/// Ignores the scheme, because sites move to HTTPS, and a final slash.
fn same_address(a: &str, b: &str) -> bool {
    let parts = |address: &str| {
        let url = Url::parse(address).ok()?;
        Some((
            url.host_str()?.to_owned(),
            url.port(),
            url.path().trim_end_matches('/').to_owned(),
        ))
    };
    match (parts(a), parts(b)) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::AgentId;

    fn verified(home_url: &str, database: Option<&str>) -> InstallationIdentity {
        InstallationIdentity {
            home_url: home_url.to_owned(),
            database_hash: database.map(str::to_owned),
            agent_id: None,
            strength: IdentityStrength::Verified,
        }
    }

    #[test]
    fn a_different_address_database_or_agent_is_a_different_site() {
        let known = InstallationIdentity {
            agent_id: Some(AgentId::random()),
            ..verified("https://example.com", Some("a"))
        };
        for found in [
            verified("https://staging.example.com", Some("a")),
            verified("https://example.com/blog", Some("a")),
            verified("https://example.com", Some("b")),
            InstallationIdentity {
                agent_id: Some(AgentId::random()),
                ..verified("https://example.com", Some("a"))
            },
        ] {
            assert_eq!(reconcile(Some(&known), found), None);
        }
    }

    #[test]
    fn harmless_differences_are_accepted_and_gaps_are_filled() {
        let known = verified("http://Example.com", None);
        let kept = reconcile(Some(&known), verified("https://example.com/", Some("a"))).unwrap();
        assert_eq!(kept.home_url, known.home_url);
        assert_eq!(kept.database_hash.as_deref(), Some("a"));
    }

    #[test]
    fn a_weak_identity_never_replaces_a_strong_one() {
        let strong = verified("https://example.com", Some("a"));
        let weak = InstallationIdentity {
            strength: IdentityStrength::PathOnly,
            ..verified("", None)
        };
        assert_eq!(reconcile(Some(&strong), weak.clone()), Some(strong.clone()));
        assert_eq!(reconcile(Some(&weak), strong.clone()), Some(strong));
    }

    #[test]
    fn files_with_another_database_belong_to_another_site() {
        let strong = verified("https://example.com", Some("a"));
        let files = |database| InstallationIdentity {
            strength: IdentityStrength::PathOnly,
            ..verified("", database)
        };
        assert_eq!(reconcile(Some(&strong), files(Some("b"))), None);
        assert_eq!(reconcile(Some(&files(Some("b"))), strong.clone()), None);
        let same = reconcile(Some(&strong), files(Some("a")));
        assert_eq!(same, Some(strong));
        // Not being able to read the settings any more doesn't lose the site.
        let known = files(Some("a"));
        assert_eq!(reconcile(Some(&known), files(None)), Some(known));
    }
}
