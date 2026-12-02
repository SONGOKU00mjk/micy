//! Model identification for ATK A9-family mice.
//!
//! USB product ids are shared between several models and the `373b:1216`
//! receiver is shared outright, so the model is chosen from the CID/MID the
//! mouse reports. Entries below are transcribed from ATK HUB 3.2.27's device
//! table (as mirrored by OpenMouse's `device-catalog.generated.ts`); only
//! settings that the protocol actually exposes are modelled.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SensorSpec {
    pub name: &'static str,
    pub min_dpi: u16,
    pub max_dpi: u16,
    pub step: u16,
}

impl SensorSpec {
    pub fn clamp(&self, dpi: u16) -> u16 {
        let clamped = dpi.clamp(self.min_dpi, self.max_dpi);
        if self.step <= 1 {
            return clamped;
        }
        let offset = clamped - self.min_dpi;
        let rounded = self.min_dpi + (offset / self.step) * self.step;
        rounded.min(self.max_dpi)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Model {
    pub name: &'static str,
    pub sensor: SensorSpec,
    /// Highest polling rate the model itself supports. The connected link can
    /// lower this further (a 1K receiver cannot do 8K).
    pub max_polling: u16,
    pub profiles: u8,
    pub dpi_rgb: bool,
    pub far_distance: bool,
    pub athletics_max: bool,
    /// NearLink hardware reports its link through `GetDeviceType`, but its
    /// dongle answers with the "wired 1K" code. The vendor table flags these
    /// models instead of trusting the raw code for the label.
    pub is_nearlink: bool,
}

const PAW3950DM: SensorSpec = SensorSpec {
    name: "PAW3950DM",
    min_dpi: 50,
    max_dpi: 36000,
    step: 50,
};
const PAW3950ULTRA: SensorSpec = SensorSpec {
    name: "PAW3950 Ultra",
    min_dpi: 10,
    max_dpi: 42000,
    step: 10,
};
const PAW3395: SensorSpec = SensorSpec {
    name: "PAW3395",
    min_dpi: 100,
    max_dpi: 30000,
    step: 50,
};
const PAW3395ULTRA: SensorSpec = SensorSpec {
    name: "PAW3395 Ultra",
    min_dpi: 100,
    max_dpi: 30000,
    step: 50,
};
const PAW3395SE: SensorSpec = SensorSpec {
    name: "PAW3395 SE",
    min_dpi: 200,
    max_dpi: 18000,
    step: 50,
};
const PAW3311: SensorSpec = SensorSpec {
    name: "PAW3311",
    min_dpi: 200,
    max_dpi: 15000,
    step: 100,
};
const CORE26K: SensorSpec = SensorSpec {
    name: "CORE26K",
    min_dpi: 50,
    max_dpi: 26000,
    step: 50,
};

const A9_DEFAULTS: Model = Model {
    name: "ATK A9 Plus",
    sensor: PAW3395,
    max_polling: 1000,
    profiles: 4,
    dpi_rgb: false,
    far_distance: false,
    athletics_max: false,
    is_nearlink: false,
};

/// `(cid, mid)` → model. The mid is the little-endian number reported by
/// command 74/137.
pub fn lookup(cid: u8, mid: u32) -> Option<Model> {
    let model = match (cid, mid) {
        (2, 26) => Model {
            is_nearlink: true,
            name: "ATK A9 Plus NK",
            sensor: PAW3950DM,
            ..A9_DEFAULTS
        },
        (2, 13) => Model {
            is_nearlink: true,
            name: "ATK A9 Plus NK",
            sensor: PAW3950ULTRA,
            max_polling: 8000,
            ..A9_DEFAULTS
        },
        (2, 4) => Model {
            is_nearlink: true,
            name: "ATK A9 Plus NK",
            sensor: PAW3395ULTRA,
            ..A9_DEFAULTS
        },
        (2, 34) => Model {
            is_nearlink: true,
            name: "ATK A9 Plus 3.0 NK",
            sensor: PAW3950ULTRA,
            max_polling: 8000,
            ..A9_DEFAULTS
        },
        (2, 83) => Model {
            name: "ATK A9 Plus Nearlink",
            sensor: PAW3395,
            ..A9_DEFAULTS
        },
        (2, 84) => Model {
            name: "ATK A9 NK",
            sensor: PAW3395SE,
            ..A9_DEFAULTS
        },
        (2, 85) => Model {
            name: "ATK A9 Pro Max",
            sensor: PAW3395ULTRA,
            ..A9_DEFAULTS
        },
        (2, 87) => Model {
            name: "ATK A9 Ultra",
            sensor: PAW3950ULTRA,
            max_polling: 8000,
            ..A9_DEFAULTS
        },
        (2, 88) => Model {
            name: "ATK A9 SE NK",
            sensor: PAW3311,
            ..A9_DEFAULTS
        },
        (2, 29) => Model {
            is_nearlink: true,
            name: "ATK A9 3.0 NK",
            sensor: CORE26K,
            ..A9_DEFAULTS
        },
        (2, 27) => Model {
            is_nearlink: true,
            name: "ATK A9 Pro Max 2.0 NK",
            sensor: PAW3950DM,
            ..A9_DEFAULTS
        },
        (2, 2) => Model {
            name: "ATK A9 Pro",
            sensor: PAW3395ULTRA,
            ..A9_DEFAULTS
        },
        _ => return None,
    };
    Some(model)
}

/// A safe fallback for ATK hardware the table does not name. The sensor range
/// is deliberately conservative; the UI still works.
pub fn fallback(product: &str) -> Model {
    let mut model = A9_DEFAULTS;
    model.name = "ATK mouse";
    model.sensor = PAW3395;
    if !product.is_empty() {
        // The caller may append the USB product string for display.
    }
    model
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_the_connected_a9_plus() {
        let model = lookup(2, 26).expect("known model");
        assert_eq!(model.name, "ATK A9 Plus NK");
        assert_eq!(model.sensor.max_dpi, 36000);
        assert!(!model.dpi_rgb);
        assert!(model.is_nearlink);
    }

    #[test]
    fn clamps_dpi_to_the_sensor_grid() {
        let spec = PAW3950DM;
        assert_eq!(spec.clamp(801), 800);
        assert_eq!(spec.clamp(1), 50);
        assert_eq!(spec.clamp(50_000), 36_000);
    }
}
