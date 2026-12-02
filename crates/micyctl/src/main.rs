//! `micyctl` — scriptable control for ATK A9-family mice.

use std::process::ExitCode;

use micy_core::device::Device;
use micy_core::discovery;
use micy_core::protocol::*;
use micy_core::KeyAction;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("micyctl: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let command = args.first().map(String::as_str).unwrap_or("info");
    match command {
        "list" => list(),
        "info" | "status" => info(),
        "battery" => battery(),
        "dpi" => dpi(),
        "set" => set(&args[1..]),
        "help" | "--help" | "-h" => {
            print_help();
            Ok(())
        }
        other => Err(format!("unknown command `{other}` (try `micyctl help`)").into()),
    }
}

fn list() -> Result<(), Box<dyn std::error::Error>> {
    let devices = discovery::enumerate();
    if devices.is_empty() {
        println!("No ATK configuration interface found.");
        return Ok(());
    }
    for device in devices {
        println!(
            "{}  {}  {}  {}",
            device.path.display(),
            device.vendor_product(),
            if device.busy { "locked" } else { "open  " },
            device.name
        );
    }
    Ok(())
}

fn connect() -> Result<Device, Box<dyn std::error::Error>> {
    Ok(Device::connect_any()?)
}

fn info() -> Result<(), Box<dyn std::error::Error>> {
    let device = connect()?;
    println!("Path          {}", device.path.display());
    println!("Product       {}", device.product);
    println!(
        "USB           {:04x}:{:04x}",
        device.vendor_id, device.product_id
    );
    println!(
        "Receiver      {}",
        if device.is_receiver { "yes" } else { "no" }
    );
    println!("Model         {}", device.identity.display_name());
    if let (Some(cid), Some(mid)) = (device.identity.cid, device.identity.mid) {
        println!("CID/MID       {cid},{mid}");
    }
    println!(
        "Sensor        {} ({}–{} DPI, step {})",
        device.identity.model.sensor.name,
        device.identity.model.sensor.min_dpi,
        device.identity.model.sensor.max_dpi,
        device.identity.model.sensor.step
    );
    if let Some(firmware) = &device.identity.firmware {
        println!("Mouse FW      {firmware}");
    }
    if let Some(firmware) = &device.identity.dongle_firmware {
        println!("Dongle FW     {firmware}");
    }
    if device.identity.link_code.is_some() || device.identity.model.is_nearlink {
        println!(
            "Link          {} (max {} Hz)",
            device.identity.link_name(),
            device.identity.max_polling
        );
    }

    let snapshot = device.read_snapshot()?;
    if let Some(level) = snapshot.battery {
        println!("Battery       {level}%");
    }
    if let Some(charging) = snapshot.charging {
        println!("Charging      {}", if charging { "yes" } else { "no" });
    }
    if let Some(config) = &snapshot.config {
        println!("Profile       {}", config.profile + 1);
        if let Some(hz) = polling_hz_from_code(config.polling_code) {
            println!("Polling       {hz} Hz");
        }
        println!(
            "Lift-off      {:.1} mm (level {})",
            config.lift_off_mm(),
            config.lift_off_level()
        );
        println!("Debounce      {} ms", config.debounce_ms);
        println!("Sleep         {} s", config.sleep_seconds);
        println!("Motion sync   {}", on_off(config.motion_sync));
        println!("Angle snap    {}", on_off(config.linear_correction));
        println!("Ripple        {}", on_off(config.ripple_control));
    }
    if let Some(code) = snapshot.sensor_mode {
        println!(
            "Sensor mode   {}",
            sensor_mode_name(code).unwrap_or("unknown")
        );
    }
    if let Some(dpi) = &snapshot.dpi {
        for (index, stage) in dpi.enabled().iter().enumerate() {
            let marker = if index == dpi.current_index as usize {
                "*"
            } else {
                " "
            };
            println!("{marker} DPI stage {}  {}", index + 1, stage.x);
        }
    }
    for (index, action) in snapshot.buttons.iter().enumerate() {
        println!("Button {index}      {action}");
    }
    Ok(())
}

fn battery() -> Result<(), Box<dyn std::error::Error>> {
    let device = connect()?;
    let level = device.battery()?;
    let charging = device.charging().unwrap_or(false);
    println!("{level}%{}", if charging { " (charging)" } else { "" });
    Ok(())
}

fn dpi() -> Result<(), Box<dyn std::error::Error>> {
    let device = connect()?;
    let block = device.dpi_block()?;
    for (index, stage) in block.enabled().iter().enumerate() {
        println!(
            "{}{}  {}",
            if index == block.current_index as usize {
                "*"
            } else {
                " "
            },
            index + 1,
            stage.x
        );
    }
    Ok(())
}

fn set(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let device = connect()?;
    let Some(field) = args.first().map(String::as_str) else {
        return Err("usage: micyctl set <dpi|active|polling|lift|debounce|sleep|motion|ripple|snap|sensor|button|profile> ...".into());
    };
    match field {
        "dpi" => {
            let stage = parse::<u8>(args.get(1), "stage")?;
            let value = parse::<u16>(args.get(2), "dpi")?;
            device.set_dpi_stage(stage, value)?;
            println!("DPI stage {stage} set to {value}.");
        }
        "active" => {
            let stage = parse::<u8>(args.get(1), "stage")?;
            device.set_active_stage(stage)?;
            println!("Active DPI stage set to {stage}.");
        }
        "polling" => {
            let hz = parse::<u16>(args.get(1), "hz")?;
            device.set_polling(hz)?;
            println!("Polling set to {hz} Hz.");
        }
        "lift" => {
            let mm = parse::<f32>(args.get(1), "millimetres")?;
            let level = lift_off_level(mm).clamp(1, 11);
            device.set_lift_off_level(level)?;
            println!("Lift-off set to {:.1} mm.", lift_off_millimetres(level));
        }
        "debounce" => {
            let ms = parse::<u8>(args.get(1), "milliseconds")?;
            device.set_debounce(ms)?;
            println!("Debounce set to {ms} ms.");
        }
        "sleep" => {
            let seconds = parse::<u16>(args.get(1), "seconds")?;
            device.set_sleep(seconds)?;
            println!("Sleep set to {seconds} s.");
        }
        "motion" => {
            let enabled = parse_bool(args.get(1))?;
            device.set_motion_sync(enabled)?;
            println!("Motion sync {}.", on_off(enabled));
        }
        "ripple" => {
            let enabled = parse_bool(args.get(1))?;
            device.set_ripple_control(enabled)?;
            println!("Ripple control {}.", on_off(enabled));
        }
        "snap" => {
            let enabled = parse_bool(args.get(1))?;
            device.set_angle_snapping(enabled)?;
            println!("Angle snapping {}.", on_off(enabled));
        }
        "sensor" => {
            let name = args.get(1).map(String::as_str).unwrap_or("authentic");
            let code = match name {
                "authentic" | "base" => 0,
                "competitive" | "game" => 4,
                "max" => 5,
                other => return Err(format!("unknown sensor mode `{other}`").into()),
            };
            device.set_sensor_mode(code)?;
            println!(
                "Sensor mode set to {}.",
                sensor_mode_name(code).unwrap_or("unknown")
            );
        }
        "button" => {
            let index = parse::<u8>(args.get(1), "button index (0-5)")?;
            let action = parse_action(args.get(2))?;
            device.set_button(index, action, matches!(action, KeyAction::Default))?;
            let confirmed = device.confirm_button(index)?;
            println!("Button {index} set to {confirmed}.");
        }
        "profile" => {
            let profile = parse::<u8>(args.get(1), "profile (1-4)")?;
            let index = profile.saturating_sub(1);
            device.set_profile(index)?;
            println!("Profile {profile} selected.");
        }
        other => return Err(format!("unknown set field `{other}`").into()),
    }
    Ok(())
}

fn parse_action(raw: Option<&String>) -> Result<KeyAction, Box<dyn std::error::Error>> {
    let raw = raw.map(String::as_str).unwrap_or("default");
    let action = match raw {
        "default" => KeyAction::Default,
        "disabled" => KeyAction::Disabled,
        "left" => KeyAction::Mouse(MouseButton::Left),
        "right" => KeyAction::Mouse(MouseButton::Right),
        "middle" => KeyAction::Mouse(MouseButton::Middle),
        "back" => KeyAction::Mouse(MouseButton::Back),
        "forward" => KeyAction::Mouse(MouseButton::Forward),
        "dpi-cycle" => KeyAction::DpiCycle,
        "dpi-up" => KeyAction::DpiUp,
        "dpi-down" => KeyAction::DpiDown,
        "scroll-up" => KeyAction::Scroll(ScrollDirection::Up),
        "scroll-down" => KeyAction::Scroll(ScrollDirection::Down),
        "scroll-left" => KeyAction::Scroll(ScrollDirection::Left),
        "scroll-right" => KeyAction::Scroll(ScrollDirection::Right),
        "profile-loop" => KeyAction::ProfileLoop,
        value if value.starts_with("profile-") => {
            let index: u8 = value["profile-".len()..].parse()?;
            KeyAction::Profile(index.saturating_sub(1).min(3))
        }
        value if value.starts_with("key:") => KeyAction::Keyboard {
            modifiers: 0,
            usage: value["key:".len()..].parse()?,
        },
        other => return Err(format!("unknown action `{other}`").into()),
    };
    Ok(action)
}

fn parse<T: std::str::FromStr>(
    value: Option<&String>,
    label: &str,
) -> Result<T, Box<dyn std::error::Error>>
where
    T::Err: std::fmt::Display,
{
    value
        .ok_or_else(|| format!("missing {label}"))?
        .parse()
        .map_err(|error| format!("invalid {label}: {error}").into())
}

fn parse_bool(value: Option<&String>) -> Result<bool, Box<dyn std::error::Error>> {
    match value.map(String::as_str) {
        Some("on") | Some("true") | Some("1") => Ok(true),
        Some("off") | Some("false") | Some("0") => Ok(false),
        _ => Err("expected on/off".into()),
    }
}

fn on_off(value: bool) -> &'static str {
    if value {
        "on"
    } else {
        "off"
    }
}

fn print_help() {
    println!(
        "micyctl — ATK A9-family configuration

USAGE:
  micyctl list
  micyctl info
  micyctl battery
  micyctl dpi
  micyctl set dpi <stage 0-7> <dpi>
  micyctl set active <stage 0-7>
  micyctl set polling <125|250|500|1000>
  micyctl set lift <millimetres>
  micyctl set debounce <milliseconds>
  micyctl set sleep <seconds>
  micyctl set motion on|off
  micyctl set ripple on|off
  micyctl set snap on|off
  micyctl set sensor authentic|competitive|max
  micyctl set button <0-5> <action>
  micyctl set profile <1-4>

BUTTON ACTIONS:
  default disabled left right middle back forward dpi-cycle dpi-up dpi-down
  scroll-up scroll-down scroll-left scroll-right profile-1..4 profile-loop
  key:<HID usage>"
    );
}
