//! "Detect" for the Location field.
//!
//! Runs only when the user clicks *Detect*. It asks ipapi.co for the
//! approximate city of the computer's public IP address (the only data sent is
//! the request itself), and falls back to the city of the system time zone,
//! which needs no network access.

use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

/// Where a detected location came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Network,
    TimeZone,
}

#[derive(Debug, Clone)]
pub struct Detected {
    pub text: String,
    pub source: Source,
}

/// Start detection on a background thread.
pub fn detect() -> Receiver<Result<Detected, String>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let result = from_network()
            .or_else(|_| from_time_zone())
            .map_err(|e| format!("Could not determine the location: {e}"));
        let _ = tx.send(result);
    });
    rx
}

fn from_network() -> Result<Detected, String> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .new_agent();
    let body = agent
        .get("https://ipapi.co/json/")
        .header(
            "User-Agent",
            concat!("pdf-signer/", env!("CARGO_PKG_VERSION")),
        )
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let field = |k: &str| {
        v.get(k)
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let city = field("city");
    let country = field("country_name");
    let text = match (city, country) {
        (Some(c), Some(n)) => format!("{c}, {n}"),
        (Some(c), None) => c.to_string(),
        (None, Some(n)) => n.to_string(),
        (None, None) => return Err("no location in the response".into()),
    };
    Ok(Detected {
        text,
        source: Source::Network,
    })
}

/// City of the IANA time zone, e.g. "Asia/Kolkata" -> "Kolkata".
pub fn from_time_zone() -> Result<Detected, String> {
    let tz = iana_time_zone::get_timezone().map_err(|e| e.to_string())?;
    city_from_tz(&tz)
        .map(|text| Detected {
            text,
            source: Source::TimeZone,
        })
        .ok_or_else(|| format!("time zone {tz} has no city"))
}

fn city_from_tz(tz: &str) -> Option<String> {
    let city = tz.rsplit('/').next()?.replace('_', " ");
    let generic = ["UTC", "GMT", "Etc", "Universal", "Zulu"];
    (!city.is_empty() && !generic.iter().any(|g| city.starts_with(g))).then_some(city)
}

#[cfg(test)]
mod tests {
    use super::city_from_tz;

    #[test]
    fn cities_from_zones() {
        assert_eq!(city_from_tz("Asia/Kolkata").as_deref(), Some("Kolkata"));
        assert_eq!(
            city_from_tz("America/New_York").as_deref(),
            Some("New York")
        );
        assert_eq!(
            city_from_tz("America/Argentina/Buenos_Aires").as_deref(),
            Some("Buenos Aires")
        );
        assert_eq!(city_from_tz("UTC"), None);
        assert_eq!(city_from_tz("Etc/GMT+5"), None);
    }
}
