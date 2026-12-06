//! Describing and recognising HID devices.

/// A HID interface found on the system.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceInfo {
    /// USB vendor id.
    pub vendor_id: u16,
    /// USB product id.
    pub product_id: u16,
    /// HID usage page of this interface.
    pub usage_page: u16,
    /// HID usage of this interface.
    pub usage: u16,
    /// USB interface number (−1 when the system does not tell).
    pub interface_number: i32,
    /// System path used to open it.
    pub path: String,
    /// Product name as the device reports it.
    pub name: String,
}

/// How a mapping names its device (`None` = any).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Match {
    /// Vendor id.
    pub vendor_id: u16,
    /// Product id.
    pub product_id: u16,
    /// Usage page.
    pub usage_page: Option<u16>,
    /// Usage.
    pub usage: Option<u16>,
    /// Interface number.
    pub interface_number: Option<i32>,
}

/// Does the interface `d` fit the description `m`?
///
/// A mapping that names an interface number only fits an interface with
/// that number; one that does not, fits every interface that matches by
/// vendor, product, usage page and usage.
pub fn matches(d: &DeviceInfo, m: &Match) -> bool {
    d.vendor_id == m.vendor_id
        && d.product_id == m.product_id
        && m.usage_page.is_none_or(|p| p == d.usage_page)
        && m.usage.is_none_or(|u| u == d.usage)
        && m.interface_number
            .is_none_or(|i| i == d.interface_number || d.interface_number < 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(i: i32, page: u16) -> DeviceInfo {
        DeviceInfo {
            vendor_id: 0x17cc,
            product_id: 0x1710,
            usage_page: page,
            usage: 1,
            interface_number: i,
            path: String::new(),
            name: "S2 MK3".into(),
        }
    }

    #[test]
    fn matching_uses_vendor_product_usage_and_interface() {
        let m = Match {
            vendor_id: 0x17cc,
            product_id: 0x1710,
            usage_page: Some(0xff01),
            usage: Some(1),
            interface_number: Some(3),
        };
        assert!(matches(&dev(3, 0xff01), &m));
        assert!(!matches(&dev(2, 0xff01), &m), "wrong interface");
        assert!(!matches(&dev(3, 0x0001), &m), "wrong usage page");
        // The system gives no interface number: not held against it.
        assert!(matches(&dev(-1, 0xff01), &m));
        let mut other = dev(3, 0xff01);
        other.product_id = 0x1720;
        assert!(!matches(&other, &m), "other product");
        // Only vendor and product named: any interface.
        let loose = Match {
            vendor_id: 0x17cc,
            product_id: 0x1710,
            ..Default::default()
        };
        assert!(matches(&dev(0, 0x0001), &loose));
    }
}
