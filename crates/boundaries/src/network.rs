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
    pub version: String,
    pub features: Vec<String>,
    /// Holds its `Cargo.toml`.
    pub folder: PathBuf,
}

pub struct Reviewed {
    pub name: &'static str,
    /// Those whose source was read. Any other may do something else with the network, so an upgrade
    /// has to be reviewed again.
    pub versions: &'static [&'static str],
    /// Would make it able to connect, so these have to stay off.
    pub forbidden_features: &'static [&'static str],
    pub reason: &'static str,
}

const fn reviewed(
    name: &'static str,
    versions: &'static [&'static str],
    reason: &'static str,
) -> Reviewed {
    Reviewed {
        name,
        versions,
        forbidden_features: &[],
        reason,
    }
}

/// Before adding a package, read what it does with the network. If the app could make a connection
/// with it, do not add it: Demonstral makes none. See `docs/local-only.md`.
pub const REVIEWED: &[Reviewed] = &[
    reviewed(
        "core-foundation-sys",
        &["0.8.7"],
        "Declares CFSocket and CFStream; nothing calls them.",
    ),
    reviewed("fluent-uri", &["0.4.1"], "Parses addresses inside URIs."),
    Reviewed {
        name: "gpui",
        versions: &["0.3.0"],
        forbidden_features: &["hot-reload"],
        reason: "Fetches images by URL through an HTTP client that the app has to supply, and \
                 Demonstral supplies none.",
    },
    reviewed(
        "gpui_http_client",
        &["0.3.0"],
        "The interface of such a client, without one that connects.",
    ),
    reviewed("http", &["1.6.0"], "Types only."),
    reviewed("http-body", &["1.1.0"], "Types only."),
    Reviewed {
        name: "jsonschema",
        versions: &["0.68.0"],
        forbidden_features: &["resolve-http", "resolve-async"],
        reason: "Connects in its own tests only, without the features that fetch schemas.",
    },
    reviewed(
        "libc",
        &["0.2.192"],
        "Declares system functions; nothing calls these.",
    ),
    reviewed("log", &["0.4.35"], "Formats addresses."),
    Reviewed {
        name: "nix",
        versions: &["0.32.0"],
        forbidden_features: &["net", "socket"],
        reason: "Its socket functions are behind features that are off.",
    },
    reviewed(
        "objc2-av-foundation",
        &["0.3.2"],
        "Declares downloads of media; nothing calls them.",
    ),
    reviewed(
        "objc2-core-foundation",
        &["0.3.2"],
        "Declares CFSocket and CFStream; nothing calls them.",
    ),
    reviewed(
        "objc2-foundation",
        &["0.2.2", "0.3.2"],
        "Declares NSURLSession and others; nothing calls them.",
    ),
    Reviewed {
        name: "rustix",
        versions: &["1.1.7"],
        forbidden_features: &["net"],
        reason: "Its socket functions are behind a feature that is off.",
    },
    reviewed("schemars", &["1.2.3"], "Describes the types of addresses."),
    reviewed("serde", &["1.0.230"], "Reads and writes addresses as data."),
    reviewed(
        "serde_core",
        &["1.0.230"],
        "Reads and writes addresses as data.",
    ),
    reviewed(
        "serde_json",
        &["1.0.157"],
        "Mentions a connection in an example in its documentation.",
    ),
    reviewed(
        "url",
        &["2.5.9"],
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
        let version = package.version.as_str();
        if !entry.versions.contains(&version) {
            found.push(format!(
                "{name} {version} was not reviewed, only another version"
            ));
        }
        for feature in &package.features {
            if entry.forbidden_features.contains(&feature.as_str()) {
                found.push(format!("{name} can connect with its feature {feature}"));
            }
        }
    }
    for entry in reviewed {
        for version in entry.versions {
            let is_needed = packages.iter().any(|(package, mentions)| {
                package.name == entry.name && package.version == *version && !mentions.is_empty()
            });
            if !is_needed {
                found.push(format!("{} {version} needs no review any more", entry.name));
            }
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
        versions: &["1.0.0"],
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
            version: "1.0.0".into(),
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
    fn an_upgrade_of_a_known_package_needs_a_new_review() {
        let reviewed = package("known", &[], &["std::net"]);
        let mut upgraded = package("known", &["connect"], &["std::net", "TcpStream"]);
        upgraded.0.version = "1.1.0".into();
        let problem = "known 1.1.0 was not reviewed, only another version";
        assert_eq!(
            unreviewed(std::slice::from_ref(&upgraded), LIST),
            ["known 1.0.0 needs no review any more", problem]
        );
        // Also if the reviewed one is still there beside it.
        assert_eq!(unreviewed(&[reviewed, upgraded], LIST), [problem]);
    }

    #[test]
    fn a_review_that_is_no_longer_needed_is_reported() {
        let expected = ["known 1.0.0 needs no review any more"];
        assert_eq!(unreviewed(&[], LIST), expected);
        assert_eq!(unreviewed(&[package("known", &[], &[])], LIST), expected);
    }
}
