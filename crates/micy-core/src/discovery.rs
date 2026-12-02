//! HID interface discovery through sysfs.
//!
//! We do not trust USB product ids alone: the `373b:1216` receiver is shared
//! by several mice, and its keyboard/mouse interfaces live beside the vendor
//! configuration collection. The configuration channel is identified from the
//! HID report descriptor instead: usage page `0xff05`, usage `0x0001`, with an
//! output report id `0x08`.

use std::fs;
use std::path::{Path, PathBuf};

pub const CONFIG_USAGE_PAGE: u16 = 0xff05;
pub const CONFIG_USAGE: u16 = 0x0001;
pub const CONFIG_REPORT_ID: u8 = 0x08;

const ATK_VENDOR_ID: u16 = 0x373b;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Collection {
    pub usage_page: u16,
    pub usage: u16,
    pub input_reports: Vec<u8>,
    pub output_reports: Vec<u8>,
    pub feature_reports: Vec<u8>,
}

impl Collection {
    pub fn has_config_channel(&self) -> bool {
        self.usage_page == CONFIG_USAGE_PAGE
            && self.usage == CONFIG_USAGE
            && self.output_reports.contains(&CONFIG_REPORT_ID)
    }
}

#[derive(Clone, Debug)]
pub struct DiscoveredDevice {
    pub path: PathBuf,
    pub sysfs: PathBuf,
    pub name: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub collections: Vec<Collection>,
    pub busy: bool,
}

impl DiscoveredDevice {
    pub fn is_config_interface(&self) -> bool {
        self.collections.iter().any(Collection::has_config_channel)
    }

    pub fn vendor_product(&self) -> String {
        format!("{:04x}:{:04x}", self.vendor_id, self.product_id)
    }
}

/// Enumerate hidraw nodes that expose the ATK configuration collection.
pub fn enumerate() -> Vec<DiscoveredDevice> {
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir("/sys/class/hidraw") else {
        return found;
    };
    for entry in entries.flatten() {
        let sysfs = entry.path();
        let Some(node) = sysfs.file_name() else {
            continue;
        };
        let node = node.to_string_lossy().to_string();
        let path = PathBuf::from(format!("/dev/{node}"));
        if !path.exists() {
            continue;
        }
        let Some((vendor_id, product_id)) = read_ids(&sysfs) else {
            continue;
        };
        if vendor_id != ATK_VENDOR_ID {
            continue;
        }
        let name = read_uevent_field(&sysfs.join("device/uevent"), "HID_NAME").unwrap_or_default();
        let descriptor = fs::read(sysfs.join("device/report_descriptor")).unwrap_or_default();
        let collections = parse_report_descriptor(&descriptor);
        let device = DiscoveredDevice {
            path: path.clone(),
            sysfs,
            name,
            vendor_id,
            product_id,
            collections,
            busy: !can_open(&path),
        };
        if device.is_config_interface() {
            found.push(device);
        }
    }
    // Prefer an interface we can actually open.
    found.sort_by_key(|d| d.busy);
    found
}

fn read_ids(sysfs: &Path) -> Option<(u16, u16)> {
    let line = read_uevent_field(&sysfs.join("device/uevent"), "HID_ID")?;
    let mut parts = line.split(':');
    let _bus = parts.next()?;
    let vendor = u16::from_str_radix(parts.next()?.trim(), 16).ok()?;
    let product = u16::from_str_radix(parts.next()?.trim(), 16).ok()?;
    Some((vendor, product))
}

fn read_uevent_field(path: &Path, key: &str) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    text.lines()
        .find_map(|line| line.strip_prefix(&format!("{key}=")))
        .map(|value| value.trim().to_string())
}

fn can_open(path: &Path) -> bool {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .is_ok()
}

/// Minimal HID report-descriptor parser: enough to recover collection usage
/// pairs and the report ids that belong to them.
pub fn parse_report_descriptor(descriptor: &[u8]) -> Vec<Collection> {
    let mut collections: Vec<Collection> = Vec::new();
    let mut stack: Vec<Collection> = Vec::new();
    let mut usage_page: u16 = 0;
    let mut report_id: u8 = 0;
    let mut locals: Vec<u32> = Vec::new();
    let mut global_stack: Vec<(u16, u8)> = Vec::new();

    let mut i = 0;
    while i < descriptor.len() {
        let prefix = descriptor[i];
        i += 1;
        if prefix == 0xfe {
            // Long item: size byte, tag byte, data.
            if i + 1 >= descriptor.len() {
                break;
            }
            let size = descriptor[i] as usize;
            i += 2 + size;
            continue;
        }
        let size = match prefix & 0b11 {
            3 => 4,
            n => n as usize,
        };
        if i + size > descriptor.len() {
            break;
        }
        let value = match size {
            0 => 0,
            1 => descriptor[i] as u32,
            2 => u16::from_le_bytes([descriptor[i], descriptor[i + 1]]) as u32,
            4 => u32::from_le_bytes([
                descriptor[i],
                descriptor[i + 1],
                descriptor[i + 2],
                descriptor[i + 3],
            ]),
            _ => 0,
        };
        i += size;

        let kind = (prefix >> 2) & 0b11;
        let tag = prefix >> 4;
        match kind {
            0 => match tag {
                0x8 | 0x9 | 0xb => {
                    // Input / Output / Feature.
                    if report_id != 0 {
                        for collection in &mut stack {
                            let list = match tag {
                                0x8 => &mut collection.input_reports,
                                0x9 => &mut collection.output_reports,
                                _ => &mut collection.feature_reports,
                            };
                            if !list.contains(&report_id) {
                                list.push(report_id);
                            }
                        }
                    }
                    locals.clear();
                }
                0xa => {
                    // Collection.
                    let raw = locals.first().copied().unwrap_or(0);
                    let page = if raw > 0xffff {
                        (raw >> 16) as u16
                    } else {
                        usage_page
                    };
                    let usage = (raw & 0xffff) as u16;
                    stack.push(Collection {
                        usage_page: page,
                        usage,
                        input_reports: Vec::new(),
                        output_reports: Vec::new(),
                        feature_reports: Vec::new(),
                    });
                    locals.clear();
                }
                0xc => {
                    if let Some(child) = stack.pop() {
                        if let Some(parent) = stack.last_mut() {
                            merge_unique(&mut parent.input_reports, &child.input_reports);
                            merge_unique(&mut parent.output_reports, &child.output_reports);
                            merge_unique(&mut parent.feature_reports, &child.feature_reports);
                        }
                        collections.push(child);
                    }
                    locals.clear();
                }
                _ => locals.clear(),
            },
            1 => match tag {
                0x0 => usage_page = value as u16,
                0x8 => report_id = value as u8,
                0xa => global_stack.push((usage_page, report_id)),
                0xb => {
                    if let Some((page, rid)) = global_stack.pop() {
                        usage_page = page;
                        report_id = rid;
                    }
                }
                _ => {}
            },
            2 => match tag {
                0x0 => locals.push(value),
                0x1 | 0x2 => locals.push(value),
                _ => {}
            },
            _ => {}
        }
    }
    // Unbalanced collections still count.
    while let Some(child) = stack.pop() {
        if let Some(parent) = stack.last_mut() {
            merge_unique(&mut parent.input_reports, &child.input_reports);
            merge_unique(&mut parent.output_reports, &child.output_reports);
            merge_unique(&mut parent.feature_reports, &child.feature_reports);
        }
        collections.push(child);
    }
    collections
}

fn merge_unique(target: &mut Vec<u8>, source: &[u8]) {
    for id in source {
        if !target.contains(id) {
            target.push(*id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(value: &str) -> Vec<u8> {
        value
            .split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    #[test]
    fn finds_the_config_collection_on_the_real_receiver() {
        // Report descriptor of hidraw6 on the 373b:1216 receiver.
        let descriptor = hex(
            "05 01 09 06 a1 01 85 02 05 07 19 e0 29 e7 15 00 25 01 75 01 95 08 \
             81 02 95 01 75 08 81 01 95 05 75 01 05 08 19 01 29 05 91 02 95 01 \
             75 03 91 01 95 06 75 08 15 00 26 ff 00 05 07 19 00 2a ff 00 81 00 \
             c0 05 0c 09 01 a1 01 85 03 a1 00 19 00 2a 3c 03 15 00 26 3c 03 95 \
             01 75 10 81 00 c0 c0 06 b1 ff 09 01 a1 01 85 09 a1 00 95 0c 75 08 \
             19 00 29 ff 15 00 25 ff 91 02 c0 c0 06 05 ff 09 01 a1 01 85 08 a1 \
             00 95 3f 75 08 19 00 29 ff 15 00 25 ff 91 02 09 02 95 3f 75 08 19 \
             00 29 ff 15 00 25 ff 81 00 c0 c0",
        );
        let collections = parse_report_descriptor(&descriptor);
        let config = collections
            .iter()
            .find(|c| c.usage_page == 0xff05 && c.usage == 1)
            .expect("config collection");
        assert_eq!(config.output_reports, vec![0x08]);
        assert_eq!(config.input_reports, vec![0x08]);
        assert!(config.has_config_channel());
    }

    #[test]
    fn ignores_a_mouse_only_descriptor() {
        let descriptor = hex(
            "05 01 09 02 a1 01 85 01 09 01 a1 00 95 05 75 01 05 09 19 01 29 05 \
             15 00 25 01 81 02 c0 c0",
        );
        let collections = parse_report_descriptor(&descriptor);
        assert!(collections.iter().all(|c| !c.has_config_channel()));
    }
}
