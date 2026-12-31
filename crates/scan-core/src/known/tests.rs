use super::*;

const PAPER: Rgb<u8> = Rgb([250, 250, 248]);
const GRAY: Rgb<u8> = Rgb([109, 115, 117]);
const BLUE: Rgb<u8> = Rgb([98, 125, 196]);
const WHITE: Rgb<u8> = Rgb([255; 3]);

/// A picture 1200 by 1600 whose last 100 rows are filler, `sheet` saying where paper lies.
fn picture(around: Rgb<u8>, sheet: impl Fn(u32, u32) -> Option<Rgb<u8>>) -> RgbImage {
    RgbImage::from_fn(1200, 1600, |x, y| {
        if y >= 1500 {
            WHITE
        } else {
            sheet(x, y).unwrap_or(around)
        }
    })
}

fn assert_corners(found: &Sheet, want: [(f32, f32); 4]) {
    for (p, (x, y)) in found.corners.0.iter().zip(want) {
        assert!(
            (p.x - x).abs() <= 3.0 && (p.y - y).abs() <= 3.0,
            "{:?} {want:?}",
            found.corners
        );
    }
}

#[test]
fn the_lower_edge_is_the_papers_and_not_the_end_of_the_filler() {
    // Print, a torn corner and a speck of dirt beside the sheet.
    let image = picture(GRAY, |x, y| {
        let on = (40..1100).contains(&x) && y < 1420 && !(x + y < 2500 && x > 1000 && y > 1300);
        let torn = x > 1050 && y < 60;
        let dirt = (1150..1156).contains(&x) && (700..706).contains(&y);
        let print = (60..1080).contains(&x) && (1390..1405).contains(&y) && x % 50 < 20;
        (dirt || (on && !torn)).then_some(if print { Rgb([30; 3]) } else { PAPER })
    });
    let found = find(&image, Strip::default()).unwrap();
    assert_corners(
        &found,
        [(40.0, 0.0), (1100.0, 0.0), (1100.0, 1420.0), (40.0, 1420.0)],
    );
    assert_eq!(found.surround, GRAY.0);
}

#[test]
fn a_front_keeps_its_side_under_the_strip_and_ends_where_the_surround_starts() {
    let image = picture(BLUE, |x, y| {
        if x < 100 {
            Some(Rgb([0; 3]))
        } else {
            (x < 1150 && y < 1420).then_some(PAPER)
        }
    });
    let strip = Strip {
        left: 100,
        right: 0,
    };
    let found = find(&image, strip).unwrap();
    assert_corners(
        &found,
        [
            (100.0, 0.0),
            (1150.0, 0.0),
            (1150.0, 1420.0),
            (100.0, 1420.0),
        ],
    );
    assert_eq!(found.surround, BLUE.0);
}

#[test]
fn a_crooked_sheet_is_found_crooked_and_one_to_the_end_of_the_data_ends_there() {
    let image = picture(GRAY, |x, y| {
        let lean = y / 50;
        (40 + lean..1100 + lean).contains(&x).then_some(PAPER)
    });
    let found = find(&image, Strip::default()).unwrap();
    assert_corners(
        &found,
        [(40.0, 0.0), (1100.0, 0.0), (1130.0, 1500.0), (70.0, 1500.0)],
    );
}

#[test]
fn a_picture_without_surroundings_is_left_to_the_general_finder() {
    let all_paper = RgbImage::from_pixel(1200, 1600, PAPER);
    assert_eq!(find(&all_paper, Strip::default()), None);
    let dark = RgbImage::from_pixel(1200, 1600, Rgb([5; 3]));
    assert_eq!(find(&dark, Strip::default()), None);
    // Surroundings on one side only still give the sheet.
    let one = picture(GRAY, |x, y| (x < 1100 && y < 1420).then_some(PAPER));
    let found = find(&one, Strip::default()).unwrap();
    assert_corners(
        &found,
        [(0.0, 0.0), (1100.0, 0.0), (1100.0, 1420.0), (0.0, 1420.0)],
    );
}

#[test]
fn print_to_the_sheets_edge_is_part_of_the_sheet() {
    let image = picture(GRAY, |x, y| {
        let on = (40..1100).contains(&x) && y < 1420;
        on.then_some(if x < 250 { Rgb([30; 3]) } else { PAPER })
    });
    let found = find(&image, Strip::default()).unwrap();
    assert_corners(
        &found,
        [(40.0, 0.0), (1100.0, 0.0), (1100.0, 1420.0), (40.0, 1420.0)],
    );
}

#[test]
fn a_sheet_as_wide_as_the_scan_is_found_by_what_lies_below_it() {
    let below = |color| picture(color, |_, y| (y < 1420).then_some(PAPER));
    let found = find(&below(GRAY), Strip::default()).unwrap();
    assert_corners(
        &found,
        [(0.0, 0.0), (1200.0, 0.0), (1200.0, 1420.0), (0.0, 1420.0)],
    );
    // A bar printed along the bottom is no surroundings.
    assert_eq!(find(&below(Rgb([150, 60, 60])), Strip::default()), None);
}
