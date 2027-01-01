//! The connections this program makes.

use std::time::Duration;

use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

/// Small questions get an answer within this, or none.
pub(crate) const ANSWER: Duration = Duration::from_secs(20);

/// The largest answer that is read. Real ones have a few kilobytes.
pub(crate) const LONGEST_ANSWER: u64 = 1024 * 1024;

/// For what is at `base`. `who` is the name Trix gives itself there.
pub(crate) fn agent(base: &str, who: &str) -> Agent {
    Agent::config_builder()
        // ureq asks for `Rustls` unless told otherwise, and for a list of
        // certificates of its own. Neither is built in, and asking for them
        // ends the program.
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .https_only(base.starts_with("https:"))
        // What is asked goes to whom it is meant for, and to nobody else.
        .max_redirects(0)
        .http_status_as_error(false)
        .user_agent(who)
        .timeout_resolve(Some(ANSWER))
        .timeout_connect(Some(ANSWER))
        .build()
        .into()
}
