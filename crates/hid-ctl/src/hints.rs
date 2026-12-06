//! Access rights: what to tell the user, and the udev rules for Linux.

/// The devices the HID mappings of Mixxx name (vendor, product, name).
/// `packaging/linux/70-cratedeck-hid.rules` is made from this table (a test
/// keeps both in step).
pub const KNOWN: &[(u16, u16, &str)] = &[
    (0x17cc, 0x1101, "Native Instruments Traktor Kontrol S2 MK1"),
    (0x17cc, 0x1120, "Native Instruments Traktor Kontrol F1"),
    (0x17cc, 0x1210, "Native Instruments Traktor Kontrol Z1"),
    (0x17cc, 0x1310, "Native Instruments Traktor Kontrol S4 MK2"),
    (0x17cc, 0x1320, "Native Instruments Traktor Kontrol S2 MK2"),
    (0x17cc, 0x1710, "Native Instruments Traktor Kontrol S2 MK3"),
    (0x17cc, 0x1720, "Native Instruments Traktor Kontrol S4 MK3"),
    (0x17cc, 0x1900, "Native Instruments Traktor Kontrol S3"),
    (0x17cc, 0x2420, "Native Instruments Traktor MX2"),
    (0x1157, 0x0300, "EKS Otus"),
    (0x054c, 0x0268, "Sony SixAxis / DualShock 3"),
    (0x057e, 0x0306, "Nintendo Wii Remote"),
    (0x057e, 0x0330, "Nintendo Wii Remote Plus"),
    (0x08e4, 0x014a, "Pioneer CDJ (HID mode)"),
    (0x08e4, 0x014b, "Pioneer CDJ (HID mode)"),
    (0x08e4, 0x0157, "Pioneer CDJ (HID mode)"),
];

/// Vendors whose devices are only recognised by hand (their Mixxx mappings
/// name no device ids). Source: Mixxx's own `res/linux/mixxx-usb-uaccess.rules`
/// lists the vendor id 06f8 (Guillemot / Hercules) without product ids; no
/// public list of the product ids of the old DJ Consoles was found, so none
/// are made up here.
pub const KNOWN_VENDORS: &[(u16, &str)] = &[(
    0x06f8,
    "Hercules (Guillemot): older DJ Consoles, mapping chosen by hand",
)];

/// The udev rules file: read/write access for the user at the console
/// (`uaccess`) to the hidraw nodes of the known devices.
pub fn udev_rules() -> String {
    let mut s = String::from(
        "# CrateDeck: access to HID controllers (Native Instruments Traktor Kontrol, EKS,\n\
         # Pioneer CDJ in HID mode, …) without root.\n\
         #\n\
         # Install:\n\
         #   sudo cp 70-cratedeck-hid.rules /etc/udev/rules.d/\n\
         #   sudo udevadm control --reload-rules && sudo udevadm trigger\n\
         # then unplug the controller and plug it in again.\n\
         #\n\
         # Generated from crates/hid-ctl/src/hints.rs – do not edit by hand.\n\n",
    );
    for (v, name) in KNOWN_VENDORS {
        s.push_str(&format!("# {name}\n"));
        s.push_str(&format!(
            "KERNEL==\"hidraw*\", SUBSYSTEM==\"hidraw\", ATTRS{{idVendor}}==\"{v:04x}\", MODE=\"0660\", TAG+=\"uaccess\"\n"
        ));
        s.push_str(&format!(
            "SUBSYSTEM==\"usb\", ENV{{DEVTYPE}}==\"usb_device\", ATTRS{{idVendor}}==\"{v:04x}\", MODE=\"0660\", TAG+=\"uaccess\"\n"
        ));
    }
    for (v, p, name) in KNOWN {
        s.push_str(&format!("# {name}\n"));
        s.push_str(&format!(
            "KERNEL==\"hidraw*\", SUBSYSTEM==\"hidraw\", ATTRS{{idVendor}}==\"{v:04x}\", ATTRS{{idProduct}}==\"{p:04x}\", MODE=\"0660\", TAG+=\"uaccess\"\n"
        ));
        s.push_str(&format!(
            "SUBSYSTEM==\"usb\", ATTRS{{idVendor}}==\"{v:04x}\", ATTRS{{idProduct}}==\"{p:04x}\", MODE=\"0660\", TAG+=\"uaccess\"\n"
        ));
    }
    s
}

/// Why opening a device failed, as far as the user can do something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Access {
    /// Linux: no right to the hidraw node – install the udev rules.
    LinuxRules,
    /// macOS: the system may ask for "Input Monitoring".
    MacInputMonitoring,
    /// Something else (the message is shown as it is).
    Other,
}

/// Classify an error text of `hid_open_path` for the platform we run on.
pub fn classify(error: &str) -> Access {
    let e = error.to_lowercase();
    let denied = e.contains("permission")
        || e.contains("denied")
        || e.contains("access")
        || e.contains("open failed")
        || e.contains("hid_open");
    if !denied {
        return Access::Other;
    }
    if cfg!(target_os = "linux") {
        Access::LinuxRules
    } else if cfg!(target_os = "macos") {
        Access::MacInputMonitoring
    } else {
        Access::Other
    }
}

/// The command that sets up the access on Linux.
pub const LINUX_COMMAND: &str = "sudo cp 70-cratedeck-hid.rules /etc/udev/rules.d/ && sudo udevadm control --reload-rules && sudo udevadm trigger";

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = include_str!("../../../packaging/linux/70-cratedeck-hid.rules");

    #[test]
    fn the_packaged_rules_file_is_the_generated_one() {
        // Regenerate with: cargo test -p hid-ctl write_rules -- --ignored
        assert_eq!(FILE.replace("\r\n", "\n"), udev_rules());
    }

    #[test]
    fn every_known_device_has_its_rule() {
        let r = udev_rules();
        for (v, p, _) in KNOWN {
            assert!(r.contains(&format!(
                "ATTRS{{idVendor}}==\"{v:04x}\", ATTRS{{idProduct}}==\"{p:04x}\""
            )));
        }
    }

    #[test]
    fn permission_errors_are_recognised() {
        assert_eq!(classify("something odd"), Access::Other);
        let a = classify("hidapi error: hid_open_path failed: Permission denied");
        assert_eq!(a == Access::Other, cfg!(target_os = "windows"));
    }

    #[test]
    #[ignore]
    fn write_rules() {
        std::fs::write(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../packaging/linux/70-cratedeck-hid.rules"
            ),
            udev_rules(),
        )
        .unwrap();
    }
}
