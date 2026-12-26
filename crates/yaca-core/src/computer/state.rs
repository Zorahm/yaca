//! Session state for Computer Use: observations, coordinate transforms, and held inputs.
//!
//! Models see screenshots scaled down to at most 1568 pixels on their long edge
//! (`crate::picture`), whereas the OS works in virtual-screen physical pixels
//! across one or more monitors (often with HiDPI scaling or negative coordinates
//! on left-hand displays). Keeping the exact `CoordinateMap` per `ObservationId`
//! lets the model read pixel coordinates directly off the image it saw while
//! Yaca maps them accurately to the physical screen.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::keys::Key;
use super::{
    ComputerBackend, ComputerError, ComputerEvent, ComputerObserver, MouseButton, Point, Rect,
    UiNode, WindowId,
};

/// How many recent observations to retain per session.
const MAX_OBSERVATIONS: usize = 16;

/// Unique identifier for one captured observation (`obs_1`, `obs_2`, ...).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ObservationId(pub String);

impl std::fmt::Display for ObservationId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Linear transform between a scaled screenshot image and physical virtual-screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoordinateMap {
    pub origin_x: i32,
    pub origin_y: i32,
    pub physical_width: u32,
    pub physical_height: u32,
    pub image_width: u32,
    pub image_height: u32,
}

impl CoordinateMap {
    pub fn new(capture_bounds: Rect, image_width: u32, image_height: u32) -> Self {
        CoordinateMap {
            origin_x: capture_bounds.x,
            origin_y: capture_bounds.y,
            physical_width: capture_bounds.width.max(1),
            physical_height: capture_bounds.height.max(1),
            image_width: image_width.max(1),
            image_height: image_height.max(1),
        }
    }

    /// Maps image pixel coordinates `(x, y)` into physical virtual-screen coordinates.
    pub fn image_to_screen(&self, x: f64, y: f64) -> Result<Point, ComputerError> {
        if !x.is_finite() || !y.is_finite() {
            return Err(ComputerError::InvalidInput(
                "coordinates must be finite numbers".into(),
            ));
        }
        let max_x = f64::from(self.image_width);
        let max_y = f64::from(self.image_height);
        if x < 0.0 || y < 0.0 || x > max_x || y > max_y {
            return Err(ComputerError::InvalidInput(format!(
                "coordinates ({x:.1}, {y:.1}) are outside the observation image bounds (0..{}, 0..{})",
                self.image_width, self.image_height
            )));
        }

        // Clamp the upper edge to the last valid pixel inside the capture rect.
        let sx = (x * f64::from(self.physical_width) / max_x)
            .round()
            .clamp(0.0, f64::from(self.physical_width.saturating_sub(1))) as i32;
        let sy = (y * f64::from(self.physical_height) / max_y)
            .round()
            .clamp(0.0, f64::from(self.physical_height.saturating_sub(1))) as i32;
        Ok(Point {
            x: self.origin_x.saturating_add(sx),
            y: self.origin_y.saturating_add(sy),
        })
    }

    /// Projects a physical screen rectangle into image pixel coordinates.
    pub fn screen_to_image(&self, rect: Rect) -> Rect {
        let sx = f64::from(self.image_width) / f64::from(self.physical_width);
        let sy = f64::from(self.image_height) / f64::from(self.physical_height);
        let x = (f64::from(rect.x - self.origin_x) * sx).round() as i32;
        let y = (f64::from(rect.y - self.origin_y) * sy).round() as i32;
        let width = (f64::from(rect.width) * sx).round().max(0.0) as u32;
        let height = (f64::from(rect.height) * sy).round().max(0.0) as u32;
        Rect {
            x,
            y,
            width,
            height,
        }
    }
}

/// One UI element remembered from an observation, keeping both image and screen bounds.
#[derive(Debug, Clone)]
pub struct StoredElement {
    pub node: UiNode,
    pub screen_bounds: Rect,
}

/// One captured observation frame.
#[derive(Debug, Clone)]
pub struct Observation {
    pub id: ObservationId,
    pub target_window: Option<WindowId>,
    /// Bounds of `target_window` at the instant this observation was recorded,
    /// so later clicks can adjust automatically if the window moved or was restored.
    pub target_window_bounds: Option<Rect>,
    pub capture_bounds: Rect,
    pub coord_map: Option<CoordinateMap>,
    pub elements: Vec<StoredElement>,
}

impl Observation {
    pub fn find_by_ref(&self, element_ref: &str) -> Option<&StoredElement> {
        self.elements
            .iter()
            .find(|el| el.node.element_ref.eq_ignore_ascii_case(element_ref.trim()))
    }

    pub fn find_by_name_and_role(&self, name: &str, role: Option<&str>) -> Option<&StoredElement> {
        let wanted_name = name.trim();
        if wanted_name.is_empty() {
            return None;
        }
        let wanted_role = role.map(str::trim).filter(|r| !r.is_empty());

        let matches_role = |el: &&StoredElement| {
            wanted_role.is_none_or(|r| el.node.role.eq_ignore_ascii_case(r))
        };

        // Prefer exact case-insensitive match before substring fallback.
        self.elements
            .iter()
            .find(|el| matches_role(el) && el.node.name.eq_ignore_ascii_case(wanted_name))
            .or_else(|| {
                let lower = wanted_name.to_ascii_lowercase();
                self.elements
                    .iter()
                    .find(|el| matches_role(el) && el.node.name.to_ascii_lowercase().contains(&lower))
            })
    }
}

/// Session-scoped state shared across `ComputerObserve`, `ComputerAct`, and `ComputerWindow`.
pub struct ComputerState {
    backend: Arc<dyn ComputerBackend>,
    observer: Option<Arc<dyn ComputerObserver>>,
    next_id: AtomicU64,
    observations: Mutex<VecDeque<Observation>>,
    /// Most recent external (non-host) target window driven by this session.
    active_window: Mutex<Option<WindowId>>,
    held_buttons: Mutex<Vec<MouseButton>>,
    held_keys: Mutex<Vec<Key>>,
}

impl ComputerState {
    pub fn new(backend: Arc<dyn ComputerBackend>) -> Self {
        Self::with_observer(backend, None)
    }

    pub fn with_observer(
        backend: Arc<dyn ComputerBackend>,
        observer: Option<Arc<dyn ComputerObserver>>,
    ) -> Self {
        ComputerState {
            backend,
            observer,
            next_id: AtomicU64::new(1),
            observations: Mutex::new(VecDeque::with_capacity(MAX_OBSERVATIONS)),
            active_window: Mutex::new(None),
            held_buttons: Mutex::new(Vec::new()),
            held_keys: Mutex::new(Vec::new()),
        }
    }

    pub fn backend(&self) -> Arc<dyn ComputerBackend> {
        self.backend.clone()
    }

    pub fn host_window(&self) -> Option<WindowId> {
        self.observer.as_ref().and_then(|o| o.host_window())
    }

    pub fn is_host_window(&self, id: WindowId) -> bool {
        self.host_window() == Some(id)
    }

    pub fn active_window(&self) -> Option<WindowId> {
        *self.active_window.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_active_window(&self, id: WindowId) {
        if self.is_host_window(id) {
            return;
        }
        *self.active_window.lock().unwrap_or_else(|e| e.into_inner()) = Some(id);
    }

    pub fn notify(&self, event: ComputerEvent) {
        if let Some(observer) = &self.observer {
            observer.on_event(event);
        }
    }

    pub fn observer_escaped(&self) -> bool {
        self.observer
            .as_ref()
            .is_some_and(|observer| observer.is_escaped())
    }

    pub fn observer_handles_escape(&self) -> bool {
        self.observer
            .as_ref()
            .is_some_and(|observer| observer.handles_physical_escape())
    }

    pub fn lower_host_window(&self) -> bool {
        self.observer
            .as_ref()
            .is_some_and(|observer| observer.lower_host_window())
    }

    pub fn record_observation(
        &self,
        target_window: Option<WindowId>,
        target_window_bounds: Option<Rect>,
        capture_bounds: Rect,
        coord_map: Option<CoordinateMap>,
        mut nodes: Vec<UiNode>,
    ) -> Observation {
        let seq = self.next_id.fetch_add(1, Ordering::Relaxed);
        let id = ObservationId(format!("obs_{seq}"));

        let elements: Vec<StoredElement> = nodes
            .drain(..)
            .map(|mut node| {
                let screen_bounds = node.bounds;
                if let Some(map) = coord_map {
                    node.bounds = map.screen_to_image(screen_bounds);
                }
                StoredElement {
                    node,
                    screen_bounds,
                }
            })
            .collect();

        if let Some(win_id) = target_window {
            self.set_active_window(win_id);
        }

        let obs = Observation {
            id,
            target_window,
            target_window_bounds,
            capture_bounds,
            coord_map,
            elements,
        };

        let mut ring = self
            .observations
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if ring.len() >= MAX_OBSERVATIONS {
            ring.pop_front();
        }
        ring.push_back(obs.clone());
        obs
    }

    pub fn latest_observation(&self) -> Option<Observation> {
        self.observations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .back()
            .cloned()
    }

    pub fn observation(&self, id: Option<&str>) -> Result<Observation, ComputerError> {
        let ring = self
            .observations
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(wanted) => ring
                .iter()
                .rev()
                .find(|obs| obs.id.0 == wanted)
                .cloned()
                .ok_or_else(|| {
                    ComputerError::NotFound(format!(
                        "observation \"{wanted}\" is not in memory; take a fresh snapshot with ComputerObserve"
                    ))
                }),
            None => ring.back().cloned().ok_or_else(|| {
                ComputerError::NotFound(
                    "no observation recorded yet; take a snapshot with ComputerObserve first".into(),
                )
            }),
        }
    }

    pub fn note_button_down(&self, button: MouseButton) {
        let mut held = self.held_buttons.lock().unwrap_or_else(|e| e.into_inner());
        if !held.contains(&button) {
            held.push(button);
        }
    }

    pub fn note_button_up(&self, button: MouseButton) {
        let mut held = self.held_buttons.lock().unwrap_or_else(|e| e.into_inner());
        held.retain(|b| *b != button);
    }

    pub fn note_key_down(&self, key: Key) {
        let mut held = self.held_keys.lock().unwrap_or_else(|e| e.into_inner());
        if !held.contains(&key) {
            held.push(key);
        }
    }

    pub fn note_key_up(&self, key: Key) {
        let mut held = self.held_keys.lock().unwrap_or_else(|e| e.into_inner());
        held.retain(|k| *k != key);
    }

    /// Releases every button and key held by this session, plus backend safety cleanup.
    pub fn release_held_inputs(&self) {
        let buttons: Vec<MouseButton> = {
            let mut held = self.held_buttons.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *held)
        };
        for button in buttons {
            let _ = self.backend.mouse_up(button);
        }
        let keys: Vec<Key> = {
            let mut held = self.held_keys.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *held)
        };
        for key in keys.into_iter().rev() {
            let _ = self.backend.key_up(key);
        }
        self.backend.release_all_inputs();
    }
}

impl Drop for ComputerState {
    fn drop(&mut self) {
        let has_buttons = !self
            .held_buttons
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty();
        let has_keys = !self
            .held_keys
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty();
        if has_buttons || has_keys {
            self.release_held_inputs();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_scaled_4k_image_to_physical_screen_and_back() {
        let bounds = Rect {
            x: -1920,
            y: 0,
            width: 3840,
            height: 2160,
        };
        let map = CoordinateMap::new(bounds, 1568, 882);

        // Origin maps to left-hand monitor origin.
        assert_eq!(
            map.image_to_screen(0.0, 0.0).unwrap(),
            Point { x: -1920, y: 0 }
        );
        // Center of scaled image maps to center of 4K display at negative X.
        assert_eq!(
            map.image_to_screen(784.0, 441.0).unwrap(),
            Point { x: 0, y: 1080 }
        );
        // Bottom-right corner clamps cleanly inside physical rect.
        assert_eq!(
            map.image_to_screen(1568.0, 882.0).unwrap(),
            Point { x: 1919, y: 2159 }
        );
        // Out of bounds fails loudly.
        assert!(map.image_to_screen(1600.0, 100.0).is_err());
        assert!(map.image_to_screen(-1.0, 10.0).is_err());

        // Element projection back into image coordinates matches center.
        let proj = map.screen_to_image(Rect {
            x: 0,
            y: 1080,
            width: 384,
            height: 216,
        });
        assert_eq!(proj.x, 784);
        assert_eq!(proj.y, 441);
        assert_eq!(proj.width, 157);
        assert_eq!(proj.height, 88);
    }
}
