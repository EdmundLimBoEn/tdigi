use serde::Serialize;

use crate::{dxcc::CountryFile, reporter::normalize_grid};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DxInfo {
    pub call: String,
    pub entity: String,
    pub prefix: String,
    pub distance_km: Option<u32>,
    pub bearing_deg: Option<u16>,
    pub approximate: bool,
}

pub fn grid_position(grid: &str) -> Option<(f64, f64)> {
    let grid = normalize_grid(grid)?;
    let b = grid.as_bytes();
    let lon = (f64::from(b[0] - b'A') * 20.0) + f64::from(b[2] - b'0') * 2.0 - 180.0;
    let lat = (f64::from(b[1] - b'A') * 10.0) + f64::from(b[3] - b'0') - 90.0;
    let (lon, lat) = if b.len() == 6 {
        (
            lon + f64::from(b[4] - b'a') / 12.0 + 1.0 / 24.0,
            lat + f64::from(b[5] - b'a') / 24.0 + 1.0 / 48.0,
        )
    } else {
        (lon + 1.0, lat + 0.5)
    };
    Some((lat, lon))
}

/// Kilometres and initial course. The numeric API uses zero if the course is undefined.
pub fn distance_bearing(from: (f64, f64), to: (f64, f64)) -> (u32, u16) {
    let (km, bearing) = path_metrics(from, to);
    (km, bearing.unwrap_or(0))
}

fn path_metrics(from: (f64, f64), to: (f64, f64)) -> (u32, Option<u16>) {
    let (lat1, lon1) = (from.0.to_radians(), from.1.to_radians());
    let (lat2, lon2) = (to.0.to_radians(), to.1.to_radians());
    let dlat = lat2 - lat1;
    let dlon = lon2 - lon1;
    let a = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    let distance = 6371.0088 * 2.0 * a.sqrt().atan2((1.0 - a).max(0.0).sqrt());
    let y = dlon.sin() * lat2.cos();
    let x = lat1.cos() * lat2.sin() - lat1.sin() * lat2.cos() * dlon.cos();
    // At coincident or antipodal centres both tangent components vanish.
    // Allow for trig roundoff here, well below even adjacent polar subsquares.
    let bearing = (x.hypot(y) > 8.0 * f64::EPSILON)
        .then(|| y.atan2(x).to_degrees().rem_euclid(360.0).round() as u16 % 360);
    (distance.round() as u32, bearing)
}

pub fn for_call(
    countries: &CountryFile,
    call: &str,
    grid: Option<&str>,
    own_grid: &str,
) -> Option<DxInfo> {
    Some(for_entity(countries.lookup(call)?, call, grid, own_grid))
}

pub(crate) fn for_entity(
    entity: crate::dxcc::Entity,
    call: &str,
    grid: Option<&str>,
    own_grid: &str,
) -> DxInfo {
    let own = grid_position(own_grid);
    let destination = grid.and_then(grid_position);
    let approximate = destination.is_none();
    let destination = destination.or(Some((entity.latitude, entity.longitude)));
    let metrics = own.zip(destination).map(|(a, b)| path_metrics(a, b));
    DxInfo {
        call: call.to_ascii_uppercase(),
        entity: entity.name,
        prefix: entity.prefix,
        distance_km: metrics.map(|m| m.0),
        bearing_deg: metrics.and_then(|m| m.1),
        approximate,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn country_and_location() {
        let c = CountryFile::bundled();
        for (call, name) in [
            ("K0EDL", "United States"),
            ("9V1AB", "Singapore"),
            ("JA1ABC", "Japan"),
            ("VK2ABC", "Australia"),
            ("9V1/K0EDL", "Singapore"),
        ] {
            assert_eq!(for_call(&c, call, None, "OJ11").unwrap().entity, name);
        }
        let exact = for_call(&c, "JA1ABC", Some("PM95"), "OJ11").unwrap();
        assert!(!exact.approximate);
        assert!(exact.distance_km.unwrap().abs_diff(5320) < 300);
        let centroid = for_call(&c, "JA1ABC", None, "OJ11").unwrap();
        assert!(centroid.approximate);
        assert_ne!(exact.distance_km, centroid.distance_km);
        assert!(
            for_call(&c, "JA1ABC", None, "")
                .unwrap()
                .distance_km
                .is_none()
        );
    }

    #[test]
    fn known_grid_pair_has_expected_great_circle_distance_and_bearing() {
        // FN31 and IO91 cell centres; independent spherical law of cosines gives
        // 5392.7 km and an initial course of 52.2 degrees.
        let actual = distance_bearing(
            grid_position("FN31").unwrap(),
            grid_position("IO91").unwrap(),
        );
        assert!(actual.0.abs_diff(5393) <= 20, "{actual:?}");
        assert!(actual.1.abs_diff(52) <= 2, "{actual:?}");
    }

    #[test]
    fn coincident_and_antipodal_centres_have_distance_but_no_unique_bearing() {
        let c = CountryFile::bundled();
        for (from, same, opposite) in [("FN31", "fn31", "OE38"), ("FN31pr", "fn31PR", "OE38pg")] {
            let here = for_call(&c, "K1ABC", Some(same), from).unwrap();
            assert_eq!((here.distance_km, here.bearing_deg), (Some(0), None));
            assert!(!here.approximate);
            let there = for_call(&c, "K1ABC", Some(opposite), from).unwrap();
            assert_eq!((there.distance_km, there.bearing_deg), (Some(20_015), None));
            assert!(!there.approximate);
        }
    }

    #[test]
    fn rounded_distance_cannot_decide_whether_a_bearing_exists() {
        let c = CountryFile::bundled();
        for (from, to, km, degrees) in [
            ("FN31", "FN32", 111, 0),
            ("AA00aa", "AA00ba", 0, 90),
            ("AA00aa", "JR09bx", 20_015, 270),
        ] {
            let info = for_call(&c, "K1ABC", Some(to), from).unwrap();
            assert_eq!(
                (info.distance_km, info.bearing_deg),
                (Some(km), Some(degrees))
            );
        }
    }

    #[test]
    fn adversarial_input_is_safe() {
        let c = CountryFile::bundled();
        for call in ["", "🚀", "K0EDL/", "X".repeat(10_000).as_str()] {
            assert!(for_call(&c, call, Some("🌏"), "XX99").is_none());
        }
        for grid in ["🌏", "FN31\0", "AA99zzzz", "FN3", ""] {
            assert!(grid_position(grid).is_none());
        }
        let alphabet = [b'A', b'9', b'/', b' ', 0, 0xff];
        let mut seed = 0x1234_5678_u32;
        for len in 0..512 {
            let mut bytes = Vec::with_capacity(len);
            for _ in 0..len {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                bytes.push(alphabet[(seed as usize) % alphabet.len()]);
            }
            let input = String::from_utf8_lossy(&bytes);
            let _ = for_call(&c, &input, Some(&input), &input);
        }
    }
}
