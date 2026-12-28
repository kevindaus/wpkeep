use crate::contracts::{ConnectionProfile, ConnectionStatus, ProfileState};

/// Sums up a site from its enabled profiles. The flag beside each profile says
/// whether WPKeep is trying to connect right now.
pub(super) fn site_status<'a>(
    paused: bool,
    profiles: impl Iterator<Item = (&'a ConnectionProfile, bool)>,
) -> ConnectionStatus {
    if paused {
        return ConnectionStatus::Paused;
    }
    let profiles: Vec<_> = profiles.filter(|(profile, _)| profile.enabled).collect();
    let any = |state| profiles.iter().any(|(profile, _)| profile.state == state);

    if any(ProfileState::Ok) {
        // A profile that was never tried does not count as a failure.
        let failing = profiles
            .iter()
            .any(|(profile, _)| profile.last_error.is_some());
        if failing {
            ConnectionStatus::Degraded
        } else {
            ConnectionStatus::Ready
        }
    } else if profiles.iter().any(|(_, trying)| *trying) {
        ConnectionStatus::Testing
    } else if any(ProfileState::ActionNeeded) {
        ConnectionStatus::ActionNeeded
    } else if any(ProfileState::Offline) {
        ConnectionStatus::Offline
    } else {
        ConnectionStatus::Registered
    }
}
