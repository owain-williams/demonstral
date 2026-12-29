//! Finds everything in the app that could reach a network, so that none of it comes in unnoticed.
//!
//! A package counts if its name or its source mentions networking, whether or not Demonstral uses
//! that part. Each one has to be in [`REVIEWED`], with the reason why it is harmless here.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

/// A package of the app, with the features that the app turns on.
#[derive(Clone, Debug)]
pub struct Package {
    pub name: String,
    pub features: Vec<String>,
    /// Holds its `Cargo.toml`.
    pub folder: PathBuf,
}

pub struct Reviewed {
    pub name: &'static str,
    /// Would make it able to connect, so these have to stay off.
    pub forbidden_features: &'static [&'static str],
    pub reason: &'static str,
}

const fn reviewed(name: &'static str, reason: &'static str) -> Reviewed {
    Reviewed {
        name,
        forbidden_features: &[],
        reason,
    }
}

/// Before adding a package, read what it does with the network. If the app could make a connection
/// with it, do not add it: Demonstral makes none. See `docs/local-only.md`.
pub const REVIEWED: &[Reviewed] = &[
    reviewed(
        "core-foundation-sys",
        "Declares CFSocket and CFStream; nothing calls them.",
    ),
    reviewed("fluent-uri", "Parses addresses inside URIs."),
    Reviewed {
        name: "gpui",
        forbidden_features: &["hot-reload"],
        reason: "Fetches images by URL through an HTTP client that the app has to supply, and \
                 Demonstral supplies none.",
    },
    reviewed(
        "gpui_http_client",
        "The interface of such a client, without one that connects.",
    ),
    reviewed("http", "Types only."),
    reviewed("http-body", "Types only."),
    Reviewed {
        name: "jsonschema",
        forbidden_features: &["resolve-http", "resolve-async"],
        reason: "Connects in its own tests only, without the features that fetch schemas.",
    },
    reviewed("libc", "Declares system functions; nothing calls these."),
    reviewed("log", "Formats addresses."),
    Reviewed {
        name: "nix",
        forbidden_features: &["net", "socket"],
        reason: "Its socket functions are behind features that are off.",
    },
    reviewed(
        "objc2-av-foundation",
        "Declares downloads of media; nothing calls them.",
    ),
    reviewed(
        "objc2-core-foundation",
        "Declares CFSocket and CFStream; nothing calls them.",
    ),
    reviewed(
        "objc2-foundation",
        "Declares NSURLSession and others; nothing calls them.",
    ),
    Reviewed {
        name: "rustix",
        forbidden_features: &["net"],
        reason: "Its socket functions are behind a feature that is off.",
    },
    reviewed("schemars", "Describes the types of addresses."),
    reviewed("serde", "Reads and writes addresses as data."),
    reviewed("serde_core", "Reads and writes addresses as data."),
    reviewed(
        "serde_json",
        "Mentions a connection in an example in its documentation.",
    ),
    reviewed(
        "url",
        "Parses URLs. Can look up host names, which nothing asks it to.",
    ),
];

/// In the name of a package that is about networking, telemetry or updates.
const NAMES: &[&str] = &[
    "analytics",
    "curl",
    "dns",
    "http",
    "hyper",
    "native-tls",
    "openssl",
    "opentelemetry",
    "posthog",
    "quinn",
    "reqwest",
    "rustls",
    "self-replace",
    "self_update",
    "sentry",
    "socket",
    "sparkle",
    "telemetry",
    "tokio",
    "tungstenite",
    "ureq",
];

/// In source code that uses, or declares, a way to connect.
const TERMS: &[&str] = &[
    "std::net",
    "core::net",
    "TcpStream",
    "TcpListener",
    "UdpSocket",
    "UnixStream",
    "UnixDatagram",
    "ToSocketAddrs",
    "getaddrinfo",
    "gethostbyname",
    "libc::socket",
    "libc::connect",
    "CFNetwork",
    "CFReadStreamCreateForHTTP",
    "CFSocket",
    "CFStreamCreatePair",
    "NSNetService",
    "NSURLConnection",
    "NSURLSession",
    "SCNetworkReachability",
    "WKWebView",
    "curl_easy",
    "nw_connection",
];

/// What of a package is about networking. Tests, examples and benchmarks do not count, because
/// they are not in the app.
pub fn mentions(package: &Package) -> io::Result<Vec<&'static str>> {
    let name = package.name.as_str();
    let mut found: Vec<_> = NAMES.iter().copied().filter(|n| name.contains(n)).collect();
    let mut folders = vec![package.folder.clone()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                let is_left_out = ["tests", "examples", "benches", "target"]
                    .iter()
                    .any(|name| entry.file_name() == *name);
                if !is_left_out {
                    folders.push(path);
                }
            } else if path.extension() == Some("rs".as_ref()) {
                find_terms(&path, &mut found)?;
            }
        }
    }
    Ok(found)
}

fn find_terms(path: &Path, found: &mut Vec<&'static str>) -> io::Result<()> {
    let source = fs::read(path)?;
    let source = String::from_utf8_lossy(&source);
    for term in TERMS {
        if !found.contains(term) && source.contains(term) {
            found.push(term);
        }
    }
    Ok(())
}

/// Describes everything that was not reviewed, or is no longer as it was then. Empty means that
/// nothing new in the app can reach a network.
///
/// `packages` are those of the app with what they mention, so that only a test has to read them.
pub fn unreviewed(packages: &[(Package, Vec<&str>)], reviewed: &[Reviewed]) -> Vec<String> {
    let known: BTreeMap<_, _> = reviewed.iter().map(|entry| (entry.name, entry)).collect();
    let mut found = Vec::new();
    for (package, mentions) in packages {
        let name = package.name.as_str();
        let Some(entry) = known.get(name) else {
            if !mentions.is_empty() {
                let mentions = mentions.join(", ");
                found.push(format!("{name} may reach a network ({mentions})"));
            }
            continue;
        };
        for feature in &package.features {
            if entry.forbidden_features.contains(&feature.as_str()) {
                found.push(format!("{name} can connect with its feature {feature}"));
            }
        }
    }
    for name in known.keys() {
        let is_needed = packages
            .iter()
            .any(|(package, mentions)| package.name == *name && !mentions.is_empty());
        if !is_needed {
            found.push(format!("{name} needs no review any more"));
        }
    }
    found.sort();
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &[Reviewed] = &[Reviewed {
        name: "known",
        forbidden_features: &["net"],
        reason: "",
    }];

    fn package(
        name: &str,
        features: &[&str],
        mentions: &[&'static str],
    ) -> (Package, Vec<&'static str>) {
        let package = Package {
            name: name.into(),
            features: features.iter().map(|&feature| feature.into()).collect(),
            folder: PathBuf::new(),
        };
        (package, mentions.to_vec())
    }

    #[test]
    fn only_what_was_reviewed_may_mention_networking() {
        let known = package("known", &["fs"], &["std::net"]);
        let plain = package("plain", &["net"], &[]);
        assert!(unreviewed(&[known.clone(), plain], LIST).is_empty());
        let new = package("new", &[], &["TcpStream", "std::net"]);
        assert_eq!(
            unreviewed(&[known, new], LIST),
            ["new may reach a network (TcpStream, std::net)"]
        );
    }

    #[test]
    fn a_feature_that_connects_is_reported_although_the_package_is_known() {
        let known = package("known", &["net"], &["std::net"]);
        assert_eq!(
            unreviewed(&[known], LIST),
            ["known can connect with its feature net"]
        );
    }

    #[test]
    fn a_review_that_is_no_longer_needed_is_reported() {
        let expected = ["known needs no review any more"];
        assert_eq!(unreviewed(&[], LIST), expected);
        assert_eq!(unreviewed(&[package("known", &[], &[])], LIST), expected);
    }
}
