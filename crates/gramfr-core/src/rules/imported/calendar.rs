const WEEKDAYS: [&str; 7] = [
    "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche",
];

pub(crate) fn weekday(day: &str, month: &str, year: &str) -> Option<&'static str> {
    let day: u32 = day.parse().ok()?;
    let year: u32 = year.parse().ok()?;
    let month: u32 = match month.to_lowercase().as_str() {
        "janvier" => 1,
        "février" => 2,
        "mars" => 3,
        "avril" => 4,
        "mai" => 5,
        "juin" => 6,
        "juillet" => 7,
        "août" | "aout" => 8,
        "septembre" => 9,
        "octobre" => 10,
        "novembre" => 11,
        "décembre" => 12,
        number => number.parse().ok()?,
    };
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || day == 0 {
        return None;
    }
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = [
        31,
        28 + u32::from(leap),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if day > days[(month - 1) as usize] {
        return None;
    }
    let previous = year - 1;
    let days_since_monday = previous * 365 + previous / 4 - previous / 100
        + previous / 400
        + days[..(month - 1) as usize].iter().sum::<u32>()
        + day
        - 1;
    // Match the pinned Grammalecte convention for the French switch in 1582.
    if (year, month, day) < (1582, 12, 10) {
        return Some(WEEKDAYS[((days_since_monday + 3) % 7) as usize]);
    }
    if (year, month, day) < (1582, 12, 20) {
        return Some("");
    }
    Some(WEEKDAYS[(days_since_monday % 7) as usize])
}
