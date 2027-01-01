//! Optional bot navigation `.nav` waypoint loader (e.g., `mc_q30th_thundergoose.nav`).

#[derive(Clone, Debug, Default)]
pub struct NavData {
    pub waypoints: Vec<[f32; 3]>,
    pub raw_size: usize,
}

impl NavData {
    /// Gracefully parse `.nav` files (supports both ASCII text triples and binary waypoint dumps).
    pub fn parse(data: &[u8]) -> Self {
        let mut waypoints = Vec::new();
        if let Ok(text) = std::str::from_utf8(data) {
            for line in text.lines() {
                let nums: Vec<f32> = line
                    .split_whitespace()
                    .filter_map(|t| t.parse::<f32>().ok())
                    .collect();
                if nums.len() >= 3 {
                    waypoints.push([nums[0], nums[1], nums[2]]);
                }
            }
        }
        if waypoints.is_empty() && data.len() >= 16 {
            // Fallback: record metadata cleanly without failing on custom binary nav formats.
            let raw_f = |o: usize| f32::from_le_bytes(data[o..o + 4].try_into().unwrap());
            let x = raw_f(4);
            let y = raw_f(8);
            let z = raw_f(12);
            if x.is_finite() && y.is_finite() && z.is_finite() && x.abs() < 65536.0 {
                waypoints.push([x, y, z]);
            }
        }
        Self {
            waypoints,
            raw_size: data.len(),
        }
    }
}
