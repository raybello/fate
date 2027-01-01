//! How the weather looks (FATE-160): what the client's weather view hands
//! the renderer each frame. [`WeatherLook`] folds into the scene lighting
//! (fog, sky, sun and the colour grade) when the frame is drawn, and its
//! wetness reaches the lit and terrain shaders, which darken wet surfaces,
//! make them glossy and pool puddles on flat ground.
//!
//! The renderer keeps the lighting the client set and the look apart, so a
//! static lighting preset and the day-night clock both work unchanged, and
//! `WeatherLook::default()` (clear) draws exactly what it did before.

use glam::Vec3;

use crate::Lighting;

/// The weather's effect on one frame. Clear by default.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct WeatherLook {
    /// Dust storm strength, 0 to 1.
    pub dust: f32,
    /// Distance fog the dust adds at full strength, per metre.
    pub dust_fog_per_m: f32,
    /// Storm colour (sky and fog), linear RGB.
    pub dust_color: Vec3,
    /// Share of the sun the dust takes at full strength.
    pub dust_sun_dim: f32,
    /// How overcast the sky is, 0 to 1 (rain clouds).
    pub overcast: f32,
    /// Cloud colour, linear RGB.
    pub cloud_color: Vec3,
    /// Share of the sun the clouds take when fully overcast.
    pub cloud_sun_dim: f32,
    /// Distance fog the clouds add when fully overcast, per metre.
    pub cloud_fog_per_m: f32,
    /// How wet surfaces are, 0 to 1.
    pub wet: f32,
    /// Share of flat ground under puddles, 0 to 1.
    pub puddles: f32,
    /// Rain strength, 0 to 1 (ripples in the puddles).
    pub rain: f32,
    /// The tint the weather hands the colour grade: a linear RGB
    /// multiplier, one when clear.
    pub grade: Vec3,
}

impl Default for WeatherLook {
    fn default() -> Self {
        Self {
            dust: 0.0,
            dust_fog_per_m: 0.0,
            dust_color: Vec3::ONE,
            dust_sun_dim: 0.0,
            overcast: 0.0,
            cloud_color: Vec3::ONE,
            cloud_sun_dim: 0.0,
            cloud_fog_per_m: 0.0,
            wet: 0.0,
            puddles: 0.0,
            rain: 0.0,
            grade: Vec3::ONE,
        }
    }
}

impl WeatherLook {
    /// True when the look changes nothing.
    pub fn is_clear(&self) -> bool {
        self.dust <= 0.0 && self.overcast <= 0.0 && self.wet <= 0.0 && self.grade == Vec3::ONE
    }

    /// The shader's weather vector: wetness, puddle share, rain, unused.
    pub(crate) fn shader_params(&self) -> [f32; 4] {
        [
            self.wet.clamp(0.0, 1.0),
            self.puddles.clamp(0.0, 1.0),
            self.rain.clamp(0.0, 1.0),
            0.0,
        ]
    }
}

impl Lighting {
    /// This lighting under `w`: the sky and fog take the storm's or the
    /// clouds' colour, scaled to the light of the hour so a night storm is
    /// dark; the fog thickens; the sun dims; and the grade takes the
    /// weather's tint.
    pub fn weathered(&self, w: &WeatherLook) -> Lighting {
        if w.is_clear() {
            return *self;
        }
        let mut l = *self;
        let dust = w.dust.clamp(0.0, 1.0);
        let cloud = w.overcast.clamp(0.0, 1.0);
        // How bright the sky is now, so a colour can be set to that level.
        let level = |c: Vec3| c.dot(Vec3::new(0.2126, 0.7152, 0.0722)).max(1e-4);
        let at_level = |c: Vec3, of: Vec3| c * (level(of) / level(c));
        if cloud > 0.0 {
            let grey_h = at_level(w.cloud_color, self.horizon);
            let grey_z = at_level(w.cloud_color, self.sky);
            l.horizon = l.horizon.lerp(grey_h, cloud);
            l.sky = l.sky.lerp(grey_z, cloud);
            l.sun_color *= 1.0 - w.cloud_sun_dim * cloud;
            l.fog_density += w.cloud_fog_per_m * cloud;
        }
        if dust > 0.0 {
            // The storm lights up a little in the sun, so its colour is set
            // to the horizon's level, not the zenith's.
            let storm = at_level(w.dust_color, self.horizon);
            l.horizon = l.horizon.lerp(storm, dust);
            l.sky = l.sky.lerp(storm, dust * 0.85);
            l.ground = l.ground.lerp(storm * 0.6, dust * 0.5);
            l.sun_color *= 1.0 - w.dust_sun_dim * dust;
            l.fog_density += w.dust_fog_per_m * dust;
            // Height fog is a thin layer; a storm fills the air instead.
            l.height_fog.0 *= 1.0 - dust;
        }
        l.grade = self.grade * w.grade;
        l
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_weather_changes_nothing() {
        let l = Lighting::preset("noon").unwrap();
        assert_eq!(l.weathered(&WeatherLook::default()), l);
    }

    #[test]
    fn a_storm_thickens_the_fog_and_dims_the_sun() {
        let l = Lighting::preset("noon").unwrap();
        let w = WeatherLook {
            dust: 1.0,
            dust_fog_per_m: 0.03,
            dust_color: Vec3::new(0.6, 0.4, 0.25),
            dust_sun_dim: 0.7,
            grade: Vec3::new(1.05, 0.97, 0.85),
            ..Default::default()
        };
        let s = l.weathered(&w);
        assert!((s.fog_density - l.fog_density - 0.03).abs() < 1e-6);
        assert!(s.sun_color.length() < l.sun_color.length() * 0.31);
        // The sky turns the storm's colour: warmer than blue.
        assert!(s.horizon.x > s.horizon.z);
        assert_eq!(s.grade, l.grade * w.grade);
    }

    #[test]
    fn a_storm_at_night_stays_dark() {
        let night = Lighting::preset("midnight").unwrap();
        let w = WeatherLook {
            dust: 1.0,
            dust_color: Vec3::new(0.6, 0.4, 0.25),
            ..Default::default()
        };
        let s = night.weathered(&w);
        let lum = |c: Vec3| c.dot(Vec3::new(0.2126, 0.7152, 0.0722));
        assert!((lum(s.horizon) - lum(night.horizon)).abs() < 1e-3);
    }
}
