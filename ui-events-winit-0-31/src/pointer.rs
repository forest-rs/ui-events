// Copyright 2026 the UI Events Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Support routines for converting pointer data from [`winit_core`].

use ui_events::pointer::{PersistentDeviceId, PointerButton, PointerOrientation, PointerType};
use winit_core::event::{
    ButtonSource, DeviceId, Force, MouseButton, PointerKind, TabletToolAngle, TabletToolButton,
    TabletToolData, TabletToolKind,
};

/// Convert a [`MouseButton`] to a [`PointerButton`].
///
/// [`MouseButton::Button6`] returns `None` because bit 5 of
/// [`PointerButton`] is reserved for [`PointerButton::PenEraser`].
pub const fn try_from_winit_button(b: MouseButton) -> Option<PointerButton> {
    Some(match b {
        MouseButton::Left => PointerButton::Primary,
        MouseButton::Right => PointerButton::Secondary,
        MouseButton::Middle => PointerButton::Auxiliary,
        MouseButton::Back => PointerButton::X1,
        MouseButton::Forward => PointerButton::X2,
        MouseButton::Button6 => return None,
        MouseButton::Button7 => PointerButton::B7,
        MouseButton::Button8 => PointerButton::B8,
        MouseButton::Button9 => PointerButton::B9,
        MouseButton::Button10 => PointerButton::B10,
        MouseButton::Button11 => PointerButton::B11,
        MouseButton::Button12 => PointerButton::B12,
        MouseButton::Button13 => PointerButton::B13,
        MouseButton::Button14 => PointerButton::B14,
        MouseButton::Button15 => PointerButton::B15,
        MouseButton::Button16 => PointerButton::B16,
        MouseButton::Button17 => PointerButton::B17,
        MouseButton::Button18 => PointerButton::B18,
        MouseButton::Button19 => PointerButton::B19,
        MouseButton::Button20 => PointerButton::B20,
        MouseButton::Button21 => PointerButton::B21,
        MouseButton::Button22 => PointerButton::B22,
        MouseButton::Button23 => PointerButton::B23,
        MouseButton::Button24 => PointerButton::B24,
        MouseButton::Button25 => PointerButton::B25,
        MouseButton::Button26 => PointerButton::B26,
        MouseButton::Button27 => PointerButton::B27,
        MouseButton::Button28 => PointerButton::B28,
        MouseButton::Button29 => PointerButton::B29,
        MouseButton::Button30 => PointerButton::B30,
        MouseButton::Button31 => PointerButton::B31,
        MouseButton::Button32 => PointerButton::B32,
    })
}

/// Convert a [`TabletToolKind`] and [`TabletToolButton`] to a [`PointerButton`].
///
/// Contact with [`TabletToolKind::Eraser`] maps to [`PointerButton::PenEraser`],
/// matching W3C Pointer Events; contact with any other tool maps to
/// [`PointerButton::Primary`].
pub const fn try_from_winit_tablet_tool_button(
    kind: TabletToolKind,
    button: TabletToolButton,
) -> Option<PointerButton> {
    Some(match button {
        TabletToolButton::Contact => match kind {
            TabletToolKind::Eraser => PointerButton::PenEraser,
            _ => PointerButton::Primary,
        },
        TabletToolButton::Barrel => PointerButton::Secondary,
        TabletToolButton::Other(1) => PointerButton::Auxiliary,
        TabletToolButton::Other(3) => PointerButton::X1,
        TabletToolButton::Other(4) => PointerButton::X2,
        TabletToolButton::Other(_) => return None,
    })
}

/// Try to convert a [`ButtonSource`] to a [`PointerButton`].
///
/// Touch contacts and unknown button sources return `None`.
pub const fn try_from_winit_button_source(source: &ButtonSource) -> Option<PointerButton> {
    match source {
        ButtonSource::Mouse(button) => try_from_winit_button(*button),
        ButtonSource::TabletTool { kind, button, .. } => {
            try_from_winit_tablet_tool_button(*kind, *button)
        }
        ButtonSource::Touch { .. } | ButtonSource::Unknown(_) => None,
        _ => None,
    }
}

/// Convert a [`TabletToolKind`] to a [`PointerType`].
pub const fn pointer_type_from_tablet_tool_kind(kind: TabletToolKind) -> PointerType {
    match kind {
        TabletToolKind::Pen
        | TabletToolKind::Eraser
        | TabletToolKind::Brush
        | TabletToolKind::Pencil
        | TabletToolKind::Airbrush => PointerType::Pen,
        TabletToolKind::Mouse | TabletToolKind::Lens => PointerType::Mouse,
        TabletToolKind::Finger => PointerType::Touch,
        _ => PointerType::Pen,
    }
}

/// Convert a [`PointerKind`] to a [`PointerType`].
pub const fn pointer_type_from_kind(kind: PointerKind) -> PointerType {
    match kind {
        PointerKind::Mouse => PointerType::Mouse,
        PointerKind::Touch(_) => PointerType::Touch,
        PointerKind::TabletTool(tool) => pointer_type_from_tablet_tool_kind(tool),
        PointerKind::Unknown => PointerType::Unknown,
        _ => PointerType::Unknown,
    }
}

/// Convert an optional winit [`DeviceId`] into a [`PersistentDeviceId`].
///
/// Shifts the raw `i64` representation by `+1` so raw id `0` stays valid.
/// Raw id `-1` maps to `None`.
pub fn persistent_device_id_from_winit(device_id: Option<DeviceId>) -> Option<PersistentDeviceId> {
    let raw = u64::from_ne_bytes(device_id?.into_raw().to_ne_bytes());
    PersistentDeviceId::new(raw.wrapping_add(1))
}

/// Convert a winit [`Force`] into a normalized `0.0..=1.0` pressure value.
///
/// Falls back to `default_pressure` when `force` is `None` or contains
/// non-finite/invalid values.
#[allow(
    clippy::cast_possible_truncation,
    reason = "winit reports force as f64 while ui-events stores pressure as f32."
)]
pub fn pressure_from_winit_force(
    force: Option<Force>,
    angle: Option<TabletToolAngle>,
    default_pressure: f32,
) -> f32 {
    let Some(force) = force else {
        return default_pressure;
    };
    let normalized = match force {
        Force::Normalized(value) => value,
        Force::Calibrated {
            force,
            max_possible_force,
        } => {
            if !force.is_finite() || !max_possible_force.is_finite() || max_possible_force <= 0.0 {
                return default_pressure;
            }
            let perpendicular = match angle {
                Some(TabletToolAngle { altitude, .. }) if altitude.is_finite() => {
                    force * altitude.sin().abs()
                }
                _ => force,
            };
            perpendicular / max_possible_force
        }
    };
    if normalized.is_finite() {
        (normalized as f32).clamp(0.0, 1.0)
    } else {
        default_pressure
    }
}

/// Extract a [`PointerOrientation`] from [`TabletToolData`].
///
/// Prefers `data.angle` when available and otherwise derives spherical angles
/// from `data.tilt`. Falls back to [`PointerOrientation::default`] when neither
/// is available or when the angles are non-finite.
#[allow(
    clippy::cast_possible_truncation,
    reason = "winit reports tablet angles as f64 while ui-events stores PointerOrientation as f32."
)]
pub fn orientation_from_tablet_tool_data(data: &TabletToolData) -> PointerOrientation {
    let Some(angle) = data.clone().angle() else {
        return PointerOrientation::default();
    };
    if angle.altitude.is_finite() && angle.azimuth.is_finite() {
        PointerOrientation {
            altitude: angle.altitude as f32,
            azimuth: angle.azimuth as f32,
        }
    } else {
        PointerOrientation::default()
    }
}

/// Extract normalized tangential pressure (`-1.0..=1.0`) from [`TabletToolData`].
pub fn tangential_pressure_from_tablet_tool_data(data: &TabletToolData) -> f32 {
    match data.tangential_force {
        Some(value) if value.is_finite() => value.clamp(-1.0, 1.0),
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit_core::event::TabletToolTilt;

    #[test]
    fn mouse_buttons_map_expected_range() {
        assert_eq!(
            try_from_winit_button(MouseButton::Left),
            Some(PointerButton::Primary)
        );
        assert_eq!(
            try_from_winit_button(MouseButton::Right),
            Some(PointerButton::Secondary)
        );
        assert_eq!(
            try_from_winit_button(MouseButton::Middle),
            Some(PointerButton::Auxiliary)
        );
        assert_eq!(
            try_from_winit_button(MouseButton::Back),
            Some(PointerButton::X1)
        );
        assert_eq!(
            try_from_winit_button(MouseButton::Forward),
            Some(PointerButton::X2)
        );
        assert_eq!(try_from_winit_button(MouseButton::Button6), None);
        assert_eq!(
            try_from_winit_button(MouseButton::Button7),
            Some(PointerButton::B7)
        );
        assert_eq!(
            try_from_winit_button(MouseButton::Button32),
            Some(PointerButton::B32)
        );
    }

    #[test]
    fn tablet_tool_buttons_respect_eraser_kind() {
        assert_eq!(
            try_from_winit_tablet_tool_button(TabletToolKind::Pen, TabletToolButton::Contact),
            Some(PointerButton::Primary)
        );
        assert_eq!(
            try_from_winit_tablet_tool_button(TabletToolKind::Eraser, TabletToolButton::Contact),
            Some(PointerButton::PenEraser)
        );
        assert_eq!(
            try_from_winit_tablet_tool_button(TabletToolKind::Pen, TabletToolButton::Barrel),
            Some(PointerButton::Secondary)
        );
    }

    #[test]
    fn pressure_handles_normalized_calibrated_and_invalid_values() {
        assert_eq!(pressure_from_winit_force(None, None, 0.5), 0.5);
        assert_eq!(
            pressure_from_winit_force(Some(Force::Normalized(0.75)), None, 0.5),
            0.75
        );
        assert_eq!(
            pressure_from_winit_force(
                Some(Force::Calibrated {
                    force: 2.0,
                    max_possible_force: 4.0,
                }),
                None,
                0.5
            ),
            0.5
        );
        assert_eq!(
            pressure_from_winit_force(
                Some(Force::Calibrated {
                    force: 2.0,
                    max_possible_force: 0.0,
                }),
                None,
                0.5
            ),
            0.5
        );
        assert_eq!(
            pressure_from_winit_force(Some(Force::Normalized(f64::NAN)), None, 0.5),
            0.5
        );
    }

    #[test]
    fn orientation_derives_from_tilt_when_angle_missing() {
        let data = TabletToolData {
            tilt: Some(TabletToolTilt { x: 45, y: 0 }),
            ..Default::default()
        };
        let orientation = orientation_from_tablet_tool_data(&data);
        assert!((orientation.altitude - core::f32::consts::FRAC_PI_4).abs() < 1e-4);
        assert!(orientation.azimuth.abs() < 1e-4);
    }

    #[test]
    fn device_id_zero_maps_to_non_zero_persistent_id() {
        assert_eq!(
            persistent_device_id_from_winit(Some(DeviceId::from_raw(0))),
            PersistentDeviceId::new(1)
        );
        assert_eq!(
            persistent_device_id_from_winit(Some(DeviceId::from_raw(-1))),
            None
        );
        assert_eq!(persistent_device_id_from_winit(None), None);
    }
}
