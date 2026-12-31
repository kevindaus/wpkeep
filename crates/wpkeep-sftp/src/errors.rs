use russh_sftp::{client::error::Error, protocol::StatusCode};
use wpkeep_core::contracts::{Effect, ErrorCode, WpKeepError};

/// Translates an error from reading. The server's own text is never passed on,
/// because it can contain anything.
pub fn reading_error(error: &Error) -> WpKeepError {
    let (code, message) = match error {
        Error::Status(status) => match status.status_code {
            StatusCode::NoSuchFile => (
                ErrorCode::FilesystemError,
                "This file or folder isn't there.",
            ),
            StatusCode::PermissionDenied => (
                ErrorCode::PermissionDenied,
                "This account may not read this file or folder.",
            ),
            StatusCode::OpUnsupported => (
                ErrorCode::Unsupported,
                "This server's SFTP can't do what WPKeep needs.",
            ),
            StatusCode::NoConnection | StatusCode::ConnectionLost => return lost(),
            _ => (
                ErrorCode::FilesystemError,
                "The server couldn't read this file or folder.",
            ),
        },
        Error::Limited(_) | Error::UnexpectedPacket => (
            ErrorCode::InvalidResponse,
            "The server sent an answer WPKeep doesn't understand.",
        ),
        // The library reports an ended connection in several ways.
        _ => return lost(),
    };
    WpKeepError::harmless(code, message)
}

/// Translates an error from a request that would have changed something. The
/// caller says what is still certain in that case.
pub fn changing_error(error: &Error) -> WpKeepError {
    let (code, message) = match error {
        Error::Status(status) => match status.status_code {
            StatusCode::PermissionDenied => (
                ErrorCode::PermissionDenied,
                "This account may not change this file or folder.",
            ),
            StatusCode::Failure => (
                ErrorCode::FilesystemError,
                "The server couldn't do this. Its disk may be full.",
            ),
            _ => return reading_error(error),
        },
        _ => return reading_error(error),
    };
    WpKeepError::harmless(code, message)
}

/// For a request that changes the site. If its answer never came, nobody knows
/// whether it was carried out.
pub fn may_have_changed(error: &Error) -> WpKeepError {
    let mut translated = changing_error(error);
    if !is_answer(error) {
        translated.effect = Effect::Unknown;
    }
    translated
}

pub fn changed(message: &str) -> WpKeepError {
    WpKeepError::harmless(ErrorCode::FileChanged, message)
}

pub fn lost() -> WpKeepError {
    WpKeepError::harmless(ErrorCode::ConnectionLost, "The connection was lost.")
}

pub fn outside() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::PathOutsideRoot,
        "This leads out of the site's folder, where WPKeep doesn't go.",
    )
}

pub fn is_missing(error: &Error) -> bool {
    matches!(error, Error::Status(status) if status.status_code == StatusCode::NoSuchFile)
}

/// Whether the server answered, and only this one thing didn't work.
pub fn is_answer(error: &Error) -> bool {
    matches!(
        error,
        Error::Status(status)
            if !matches!(status.status_code, StatusCode::NoConnection | StatusCode::ConnectionLost)
    )
}
