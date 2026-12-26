//! Optional, transient controls. Only geometry crosses the tracking boundary.
use super::{Mob, riders};
use horizon_core::geometry::{Aabb, Vec3};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Part {
    center: [f32; 3],
    size: [f32; 3],
}

const MAX_SEAT_OFFSET: f32 = 16.0;

fn bounded(values: [f32; 3], max: f32) -> bool {
    values.into_iter().all(|x| x.abs() <= max)
}

impl Part {
    fn valid(&self) -> bool {
        bounded(self.center, 32.0) && self.size.iter().all(|&s| (0.01..=16.0).contains(&s))
    }

    fn bounds(&self, m: &Mob) -> Aabb {
        let scale = riders::scale(m);
        let center = riders::seat(self.center.map(|v| f64::from(v) * scale), 0.0, m.position, m.body_yaw);
        let [x, y, z] = self.size.map(|v| f64::from(v) * scale * 0.5);
        Aabb::new(center, center).inflate(Vec3::new(x, y, z))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Geometry {
    parts: [Option<Part>; 8],
    seats: [Option<[f32; 3]>; 8],
}

#[derive(Clone, Debug, Default)]
pub struct Controls {
    geometry: Geometry,
    pub hit: Option<u32>,
    pub pilot: Option<u32>,
    pub intent: Option<[f32; 3]>,
}

impl Mob {
    pub fn custom_live(&self) -> bool {
        self.alive() && !self.removed && !self.kind.id.starts_with("minecraft:")
    }

    pub fn set_part(&mut self, slot: u32, center: Option<[f32; 3]>, size: [f32; 3]) -> bool {
        let part = center.map(|center| Part { center, size });
        if !self.custom_live() || slot >= 8 || part.as_ref().is_some_and(|p| !p.valid()) {
            return false;
        }
        self.custom_controls.get_or_insert_default().geometry.parts[slot as usize] = part;
        true
    }

    pub fn set_seat(&mut self, seat: u32, offset: Option<[f32; 3]>) -> bool {
        let i = seat as usize;
        if !self.custom_live() || i >= self.kind.passenger_attachments.len().clamp(1, 8)
            || offset.is_some_and(|d| !bounded(d, MAX_SEAT_OFFSET))
        {
            return false;
        }
        self.custom_controls.get_or_insert_default().geometry.seats[i] = offset;
        true
    }

    pub fn seat_offset(&self, seat: usize) -> [f64; 3] {
        self.custom_controls.as_ref().and_then(|c| c.geometry.seats.get(seat).copied().flatten())
            .unwrap_or_default().map(f64::from)
    }

    pub fn control_metadata(&self) -> Option<String> {
        let g = &self.custom_controls.as_ref()?.geometry;
        if !self.custom_live() || !(self.multipart() || g.seats.iter().any(Option::is_some)) {
            return None;
        }
        serde_json::to_string(g).ok()
    }

    pub fn receive_controls(&mut self, data: &str) {
        if self.kind.id.starts_with("minecraft:") || data.len() > 4096 {
            return;
        }
        if data.is_empty() {
            self.custom_controls = None;
        } else if let Ok(g) = serde_json::from_str::<Geometry>(data)
            && g.parts.iter().flatten().all(Part::valid)
            && g.seats.iter().flatten().all(|&d| bounded(d, MAX_SEAT_OFFSET))
        {
            self.custom_controls.get_or_insert_default().geometry = g;
        }
    }

    pub fn multipart(&self) -> bool {
        self.custom_controls.as_ref().is_some_and(|c| c.geometry.parts.iter().any(Option::is_some))
    }

    pub fn hit_boxes(&self) -> impl Iterator<Item = (Option<u32>, Aabb)> + '_ {
        let multi = self.multipart();
        let base = (!multi).then(|| (None, self.bounds()));
        base.into_iter().chain(self.custom_controls.iter()
            .filter(move |_| multi && self.alive() && !self.removed)
            .flat_map(|c| c.geometry.parts.iter().enumerate())
            .filter_map(|(i, p)| Some((Some(i as u32), p.as_ref()?.bounds(self)))))
    }

    pub fn part_at(&self, at: Vec3) -> Option<u32> {
        self.hit_boxes().find(|(_, b)| b.distance_squared_to_point(at) < 1e-10)?.0
    }

    pub fn pilot(&self) -> Option<u32> {
        self.custom_controls.as_ref()?.pilot
    }

    pub fn release_flight(&mut self) {
        if let Some(c) = self.custom_controls.as_mut() && c.pilot.take().is_some() {
            c.intent = None;
            self.velocity = Vec3::ZERO;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dragon() -> Mob {
        let mut kind = (*crate::mobs::sensor_scan_tests::kind()).clone();
        kind.id = "demo:dragon".into();
        kind.passenger_attachments = vec![[0.0, 1.0, 0.0], [0.0, 1.5, -0.5]];
        Mob::new(42, std::sync::Arc::new(kind), Vec3::ZERO, 0.0)
    }

    #[test]
    fn seat_round_trip_reset_and_limits() {
        let mut host = dragon();
        let mut peer = dragon();
        let seat = |m: &Mob| riders::passenger_attachment_at(m, 1);
        let base = seat(&host);
        assert!(!host.set_seat(2, Some([0.0; 3])));
        for axis in 0..3 {
            for limit in [-16.0, 16.0] {
                let mut d = [0.0; 3];
                d[axis] = limit;
                assert!(host.set_seat(1, Some(d)));
                peer.receive_controls(&host.control_metadata().unwrap());
                assert_eq!(peer.seat_offset(1), d.map(f64::from));
                d[axis] = limit * 1.001;
                assert!(!host.set_seat(1, Some(d)));
                let mut bad = host.custom_controls.as_ref().unwrap().geometry.clone();
                bad.seats[1] = Some(d);
                peer.receive_controls(&serde_json::to_string(&bad).unwrap());
                assert_eq!(peer.seat_offset(1)[axis], f64::from(limit));
            }
        }
        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(!host.set_seat(1, Some([0.0, invalid, 0.0])));
        }
        assert!(host.set_seat(1, Some([2.0, 0.25, -0.5])));
        host.custom_controls.as_mut().unwrap().pilot = Some(300);
        peer.receive_controls(&host.control_metadata().unwrap());
        assert_eq!(peer.pilot(), None);
        assert_eq!(seat(&peer), seat(&host));
        assert_eq!(seat(&host)[1], base[1] + 0.25);
        assert_eq!(host.seat_offset(0), [0.0; 3]);
        assert!(host.set_seat(1, None));
        peer.receive_controls(&host.control_metadata().unwrap_or_default());
        assert_eq!(seat(&host), base);
        assert_eq!(seat(&peer), base);
    }

    #[test]
    fn head_body_tail_and_gaps() {
        let mut m = dragon();
        let base = m.bounds();
        assert!(!m.set_part(8, Some([0.0; 3]), [1.0; 3]));
        assert!(!m.set_part(0, Some([0.0; 3]), [0.0; 3]));
        for i in 0..3 {
            assert!(m.set_part(i, Some([0.0, 1.0, 2.0 - i as f32 * 2.0]), [1.0; 3]));
        }
        let mut peer = dragon();
        peer.receive_controls(&m.control_metadata().unwrap());
        let strike = |m: &Mob, z| {
            let start = Vec3::new(-3.0, 1.0, z);
            let end = Vec3::new(3.0, 1.0, z);
            m.hit_boxes().filter_map(|(_, b)| b.clip(start, end))
                .min_by(|a, b| a.x.total_cmp(&b.x)).and_then(|at| m.part_at(at))
        };
        for mob in [&m, &peer] {
            assert_eq!(strike(mob, 2.0), Some(0));
            assert_eq!(strike(mob, 1.0), None);
            assert_eq!(strike(mob, 0.0), Some(1));
            assert_eq!(strike(mob, -2.0), Some(2));
        }
        assert!(m.set_part(3, Some([0.0, 1.0, 0.0]), [1.0; 3]));
        assert_eq!(strike(&m, 0.0), Some(1));
        assert_eq!(base, m.bounds());
        m.body_yaw = 90.0;
        assert_eq!(strike(&m, 2.0), None);
        m.health = 0.0;
        assert_eq!(m.hit_boxes().count(), 0);
        assert!(m.control_metadata().is_none());
    }
}
