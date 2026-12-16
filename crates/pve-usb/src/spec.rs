//! Parses and writes the value of a `usbN` VM config key:
//! `[[host=]<vendor:product|bus-port|spice>][,mapping=<id>][,usb3=<0|1>]`.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UsbTarget {
    /// `host=046d:c52b`: a device by vendor and product id, on one node.
    Device { vendor: String, product: String },
    /// `host=1-2.3`: whatever device is in this physical port, on one node.
    Port { path: String },
    /// `mapping=name`: a cluster resource mapping.
    Mapping { name: String },
    /// `host=spice`: SPICE USB redirection.
    Spice,
    /// A value this app does not understand. It is kept as it is.
    Unknown(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsbSpec {
    pub target: UsbTarget,
    pub usb3: Option<bool>,
    /// Other `key=value` options, kept in order so a move does not drop them.
    pub extra: Vec<(String, String)>,
}

fn hex_id(s: &str) -> Option<String> {
    let s = s.trim();
    let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    if s.is_empty() || s.len() > 4 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("{:0>4}", s.to_ascii_lowercase()))
}

/// `1234:abcd` (with or without `0x`) as lower-case `1234:abcd`.
pub fn parse_device_id(s: &str) -> Option<(String, String)> {
    let (v, p) = s.split_once(':')?;
    Some((hex_id(v)?, hex_id(p)?))
}

/// True for a port path such as `1-2` or `2-1.4.3`.
pub fn is_port_path(s: &str) -> bool {
    match s.split_once('-') {
        Some((bus, ports)) => {
            !bus.is_empty()
                && bus.chars().all(|c| c.is_ascii_digit())
                && !ports.is_empty()
                && ports.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        }
        None => false,
    }
}

/// Splits a Proxmox property string (`a=1,b=2,bare`) into pairs. A bare first
/// value gets `default_key`.
pub fn property_pairs(s: &str, default_key: &str) -> Vec<(String, String)> {
    s.split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .enumerate()
        .map(|(i, part)| match part.split_once('=') {
            Some((k, v)) => (k.trim().to_string(), v.trim().to_string()),
            None if i == 0 => (default_key.to_string(), part.to_string()),
            None => (part.to_string(), String::new()),
        })
        .collect()
}

impl UsbSpec {
    pub fn parse(value: &str) -> UsbSpec {
        let mut host = None;
        let mut mapping = None;
        let mut usb3 = None;
        let mut extra = vec![];
        for (k, v) in property_pairs(value, "host") {
            match k.as_str() {
                "host" => host = Some(v),
                "mapping" => mapping = Some(v),
                "usb3" => usb3 = Some(v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on")),
                _ => extra.push((k, v)),
            }
        }
        let target = match (host, mapping) {
            (None, Some(name)) if !name.is_empty() => UsbTarget::Mapping { name },
            (Some(h), None) if h.eq_ignore_ascii_case("spice") => UsbTarget::Spice,
            (Some(h), None) if is_port_path(&h) => UsbTarget::Port { path: h },
            (Some(h), None) => match parse_device_id(&h) {
                Some((vendor, product)) => UsbTarget::Device { vendor, product },
                None => UsbTarget::Unknown(value.trim().to_string()),
            },
            _ => UsbTarget::Unknown(value.trim().to_string()),
        };
        UsbSpec { target, usb3, extra }
    }

    /// The config value to write. An unknown value comes back as it was read.
    pub fn to_config(&self) -> String {
        let mut out = match &self.target {
            UsbTarget::Device { vendor, product } => format!("host={vendor}:{product}"),
            UsbTarget::Port { path } => format!("host={path}"),
            UsbTarget::Mapping { name } => format!("mapping={name}"),
            UsbTarget::Spice => "host=spice".to_string(),
            UsbTarget::Unknown(raw) => return raw.clone(),
        };
        if let Some(u) = self.usb3 {
            out.push_str(if u { ",usb3=1" } else { ",usb3=0" });
        }
        for (k, v) in &self.extra {
            out.push(',');
            out.push_str(k);
            if !v.is_empty() {
                out.push('=');
                out.push_str(v);
            }
        }
        out
    }

    pub fn kind(&self) -> &'static str {
        match self.target {
            UsbTarget::Device { .. } => "host",
            UsbTarget::Port { .. } => "port",
            UsbTarget::Mapping { .. } => "mapping",
            UsbTarget::Spice => "spice",
            UsbTarget::Unknown(_) => "other",
        }
    }

    /// What the spec points at. Two entries with the same identity compete for
    /// the same device. Host and port ids are only unique on one node. SPICE
    /// and unknown values are never the same device, so they get the slot's
    /// own id (`owner`, such as `pve1/101/usb0`).
    pub fn identity(&self, node: &str, owner: &str) -> String {
        match &self.target {
            UsbTarget::Device { vendor, product } => format!("host:{node}:{vendor}:{product}"),
            UsbTarget::Port { path } => format!("port:{node}:{path}"),
            UsbTarget::Mapping { name } => format!("mapping:{name}"),
            UsbTarget::Spice | UsbTarget::Unknown(_) => format!("slot:{owner}"),
        }
    }

    /// True if host or port ids in this spec only mean something on one node.
    pub fn node_bound(&self) -> bool {
        matches!(self.target, UsbTarget::Device { .. } | UsbTarget::Port { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_forms() {
        assert_eq!(
            UsbSpec::parse("host=046D:C52B,usb3=1").target,
            UsbTarget::Device { vendor: "046d".into(), product: "c52b".into() }
        );
        assert_eq!(UsbSpec::parse("0x46d:0xc52b").to_config(), "host=046d:c52b");
        assert_eq!(UsbSpec::parse("host=1-2.3").target, UsbTarget::Port { path: "1-2.3".into() });
        assert_eq!(UsbSpec::parse("mapping=keyboard,usb3=1").to_config(), "mapping=keyboard,usb3=1");
        assert_eq!(UsbSpec::parse("spice").target, UsbTarget::Spice);
        assert_eq!(UsbSpec::parse("host=nonsense").to_config(), "host=nonsense");
        assert_eq!(UsbSpec::parse("host=1-2,usb3=0,foo=bar").to_config(), "host=1-2,usb3=0,foo=bar");
    }

    #[test]
    fn identities() {
        let a = UsbSpec::parse("host=046d:c52b");
        let b = UsbSpec::parse("host=046d:c52b,usb3=1");
        assert_eq!(a.identity("pve1", "x"), b.identity("pve1", "y"));
        assert_ne!(a.identity("pve1", "x"), a.identity("pve2", "x"));
        let m = UsbSpec::parse("mapping=kb");
        assert_eq!(m.identity("pve1", "x"), m.identity("pve2", "y"));
        let s = UsbSpec::parse("spice");
        assert_ne!(s.identity("pve1", "pve1/100/usb0"), s.identity("pve1", "pve1/101/usb0"));
    }

    #[test]
    fn port_paths() {
        assert!(is_port_path("1-2"));
        assert!(is_port_path("2-1.4.3"));
        assert!(!is_port_path("1-"));
        assert!(!is_port_path("1-2."));
        assert!(!is_port_path("046d:c52b"));
    }
}
