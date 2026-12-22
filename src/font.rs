//! Small capital letters of the pixel room, five pixels high, for what is carved and painted there.
use crate::scene::Canvas;

/// The rows of a letter from the top, a digit for each: its bits are the pixels.
fn glyph(c: char) -> Option<(i32, [u8; 5])> {
    Some(match c {
        'A' | 'А' => (3, [2, 5, 7, 5, 5]),
        'B' | 'В' => (3, [6, 5, 6, 5, 6]),
        'C' | 'С' => (3, [3, 4, 4, 4, 3]),
        'D' => (3, [6, 5, 5, 5, 6]),
        'E' | 'Е' => (3, [7, 4, 6, 4, 7]),
        'F' => (3, [7, 4, 6, 4, 4]),
        'G' => (3, [3, 4, 5, 5, 3]),
        'H' | 'Н' => (3, [5, 5, 7, 5, 5]),
        'I' | 'І' => (1, [1, 1, 1, 1, 1]),
        'J' => (3, [1, 1, 1, 5, 2]),
        'K' | 'К' => (3, [5, 5, 6, 5, 5]),
        'L' => (3, [4, 4, 4, 4, 7]),
        'M' | 'М' => (5, [17, 27, 21, 17, 17]),
        'N' => (4, [9, 13, 11, 9, 9]),
        'O' | 'О' => (3, [2, 5, 5, 5, 2]),
        'P' | 'Р' => (3, [6, 5, 6, 4, 4]),
        'Q' => (3, [2, 5, 5, 6, 3]),
        'R' => (3, [6, 5, 6, 5, 5]),
        'S' => (3, [3, 4, 2, 1, 6]),
        'T' | 'Т' => (3, [7, 2, 2, 2, 2]),
        'U' => (3, [5, 5, 5, 5, 7]),
        'V' => (3, [5, 5, 5, 5, 2]),
        'W' => (5, [17, 17, 21, 21, 10]),
        'X' | 'Х' => (3, [5, 5, 2, 5, 5]),
        'Y' => (3, [5, 5, 2, 2, 2]),
        'Z' => (3, [7, 1, 2, 4, 7]),
        '0' => (3, [7, 5, 5, 5, 7]),
        '1' => (3, [2, 6, 2, 2, 7]),
        '2' => (3, [6, 1, 2, 4, 7]),
        '3' | 'З' => (3, [6, 1, 2, 1, 6]),
        '4' => (3, [5, 5, 7, 1, 1]),
        '5' => (3, [7, 4, 6, 1, 6]),
        '6' => (3, [3, 4, 7, 5, 7]),
        '7' => (3, [7, 1, 2, 2, 2]),
        '8' => (3, [7, 5, 7, 5, 7]),
        '9' => (3, [7, 5, 7, 1, 6]),
        'Б' => (3, [7, 4, 6, 5, 6]),
        'Г' => (3, [7, 4, 4, 4, 4]),
        'Ґ' => (3, [1, 7, 4, 4, 4]),
        'Д' => (5, [6, 10, 10, 31, 17]),
        'Є' => (3, [3, 4, 6, 4, 3]),
        'Ж' => (5, [21, 14, 4, 14, 21]),
        'И' => (4, [9, 9, 11, 13, 9]),
        'Й' => (4, [6, 9, 11, 13, 9]),
        'Ї' => (3, [5, 0, 2, 2, 2]),
        'Л' => (3, [3, 5, 5, 5, 5]),
        'П' => (3, [7, 5, 5, 5, 5]),
        'У' => (3, [5, 5, 3, 1, 6]),
        'Ф' => (5, [14, 21, 21, 14, 4]),
        'Ц' => (4, [10, 10, 10, 15, 1]),
        'Ч' => (3, [5, 5, 3, 1, 1]),
        'Ш' => (5, [21, 21, 21, 21, 31]),
        'Щ' => (6, [42, 42, 42, 63, 1]),
        'Ь' => (3, [4, 4, 6, 5, 6]),
        'Ъ' => (4, [12, 4, 6, 5, 6]),
        'Ы' => (5, [17, 17, 25, 21, 25]),
        'Э' => (3, [6, 1, 3, 1, 6]),
        'Ю' => (5, [18, 21, 29, 21, 18]),
        'Я' => (3, [3, 5, 3, 5, 5]),
        'Ё' => (3, [5, 7, 6, 4, 7]),
        '%' => (3, [5, 1, 2, 4, 5]),
        '-' => (3, [0, 0, 7, 0, 0]),
        '_' => (3, [0, 0, 0, 0, 7]),
        '.' => (1, [0, 0, 0, 0, 1]),
        '+' => (3, [0, 2, 7, 2, 0]),
        '&' => (3, [2, 5, 2, 5, 3]),
        '#' => (5, [10, 31, 10, 31, 10]),
        '(' => (2, [1, 2, 2, 2, 1]),
        ')' => (2, [2, 1, 1, 1, 2]),
        '\'' => (1, [1, 1, 0, 0, 0]),
        '!' => (1, [1, 1, 1, 0, 1]),
        ' ' => (2, [0; 5]),
        _ => return None,
    })
}

fn all(s: &str) -> Option<Vec<(i32, [u8; 5])>> {
    s.chars().flat_map(char::to_uppercase).map(glyph).collect()
}

/// None if there is a letter we have not drawn.
pub fn width(s: &str) -> Option<i32> {
    Some((all(s)?.iter().map(|g| g.0 + 1).sum::<i32>() - 1).max(0))
}

pub fn draw(c: &mut Canvas, s: &str, col: u32, x: i32, y: i32) {
    let mut x = x;
    for (w, rows) in all(s).unwrap_or_default() {
        for (k, r) in rows.iter().enumerate() {
            for b in (0..w).filter(|b| r >> (w - 1 - b) & 1 == 1) {
                c.r(col, x + b, y + k as i32, 1, 1);
            }
        }
        x += w + 1;
    }
}

/// A name in one or two lines of at most `max` pixels, broken where a word ends and cut if it must be.
pub fn lines(s: &str, max: i32) -> Option<Vec<String>> {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if width(&s)? <= max {
        return Some(vec![s]);
    }
    let cut = |s: &str| {
        let mut t = s.to_string();
        while width(&t).unwrap_or(0) > max {
            let mut v: Vec<char> = t.trim_end_matches('.').chars().collect();
            v.pop();
            t = v.into_iter().collect::<String>().trim_end().to_string() + "..";
        }
        t
    };
    let v: Vec<char> = s.chars().collect();
    let ends = |i: usize| matches!(v[i - 1], '-' | '_' | '.' | ' ') || v[i - 1].is_lowercase() && v[i].is_uppercase();
    let halves = |i: usize| [v[..i].iter().collect::<String>().trim().to_string(), v[i..].iter().collect::<String>().trim().to_string()];
    // The first line may be longer than the sign only if there is no better place to break.
    let best = (1..v.len()).filter(|&i| ends(i)).map(halves).min_by_key(|h| h.iter().map(|l| width(l).unwrap_or(0)).max());
    Some(best.map_or(vec![cut(&s)], |h| h.iter().map(|l| cut(l)).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_fit() {
        let f = |s: &str| lines(s, 37).unwrap();
        assert_eq!(f("Shop"), ["Shop"]);
        assert_eq!(f("agent-office"), ["agent-", "office"]);
        assert_eq!(f("TotalSilence"), ["Total", "Silence"]);
        assert_eq!(f("Їжак і Ґанок"), ["Їжак і", "Ґанок"]);
        for s in ["abcdefghijklmnop", "averyveryverylongword-x", "MMMMMMMMMMMMMMMMMMM"] {
            assert!(f(s).iter().all(|l| width(l).unwrap() <= 37), "{s}");
        }
        assert!(lines("日本", 37).is_none());
        for c in "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789АБВГҐДЕЄЖЗИІЇЙКЛМНОПРСТУФХЦЧШЩЬЮЯЫЭЪЁ".chars() {
            let (w, r) = glyph(c).unwrap();
            assert!(r.iter().all(|&b| (b as i32) < 1 << w), "{c}");
        }
    }
}
