//! Says why no answer came.

use std::error::Error;

use wpkeep_core::contracts::{ErrorCode, WpKeepError};

pub fn no_answer(error: &reqwest::Error) -> WpKeepError {
    let (code, message) = if let Some(problem) = tls_problem(error) {
        (ErrorCode::TlsInvalid, problem)
    } else if error.is_dns() {
        (
            ErrorCode::DnsFailed,
            "The site's address couldn't be found.",
        )
    } else if error.is_connect() || error.is_timeout() {
        (
            ErrorCode::ConnectTimeout,
            "The site's server can't be reached.",
        )
    } else {
        (
            ErrorCode::ConnectionLost,
            "The connection to the site was lost.",
        )
    };
    WpKeepError::harmless(code, message)
}

fn tls_problem(error: &reqwest::Error) -> Option<&'static str> {
    use rustls::{CertificateError, Error::InvalidCertificate};

    let mut next: Option<&(dyn Error + 'static)> = Some(error);
    while let Some(error) = next {
        match error.downcast_ref::<rustls::Error>() {
            Some(InvalidCertificate(
                CertificateError::Expired | CertificateError::ExpiredContext { .. },
            )) => return Some("The site's certificate has expired. Renew it at the host."),
            Some(InvalidCertificate(_)) => {
                return Some("The site's certificate isn't valid. Correct it at the host.");
            }
            Some(_) => return Some("The site couldn't set up a secure connection."),
            // An I/O error doesn't name what it wraps as its source.
            None => {
                next = match error.downcast_ref::<std::io::Error>() {
                    Some(error) => error.get_ref().map(|inner| inner as _),
                    None => error.source(),
                }
            }
        }
    }
    None
}
