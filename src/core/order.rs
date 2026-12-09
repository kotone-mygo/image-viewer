//! Natural sort: case-insensitive names, digit runs compared numerically, and
//! equal prefixes decided by the full path (spec §5.3).

use std::cmp::Ordering;
use std::path::Path;

pub fn natural_cmp(a: &Path, b: &Path) -> Ordering {
    let an = a.file_name().and_then(|s| s.to_str()).unwrap_or_default();
    let bn = b.file_name().and_then(|s| s.to_str()).unwrap_or_default();
    natural_cmp_str(an, bn).then_with(|| a.as_os_str().cmp(b.as_os_str()))
}

pub fn natural_cmp_str(a: &str, b: &str) -> Ordering {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut i = 0;
    let mut j = 0;
    while i < a.len() && j < b.len() {
        let ca = a[i];
        let cb = b[j];
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let (na, ni) = number(&a, i);
            let (nb, nj) = number(&b, j);
            match na.cmp(&nb) {
                Ordering::Equal => {}
                other => return other,
            }
            i = ni;
            j = nj;
            continue;
        }
        if ca.is_ascii_digit() != cb.is_ascii_digit() {
            // Numbers sort before letters when the two runs differ in kind.
            return ca.is_ascii_digit().cmp(&cb.is_ascii_digit()).reverse();
        }
        let la = ca.to_lowercase().next().unwrap_or(ca);
        let lb = cb.to_lowercase().next().unwrap_or(cb);
        match la.cmp(&lb) {
            Ordering::Equal => {
                i += 1;
                j += 1;
            }
            other => return other,
        }
    }
    (a.len() - i).cmp(&(b.len() - j))
}

fn number(chars: &[char], start: usize) -> (u128, usize) {
    let mut value: u128 = 0;
    let mut i = start;
    while i < chars.len() && chars[i].is_ascii_digit() {
        value = value
            .saturating_mul(10)
            .saturating_add(u128::from(chars[i] as u8 - b'0'));
        i += 1;
    }
    (value, i)
}

#[cfg(test)]
mod tests {
    use super::natural_cmp_str;
    use std::cmp::Ordering;
    use std::path::Path;

    #[test]
    fn numbers_sort_numerically() {
        assert_eq!(natural_cmp_str("img2.jpg", "img10.jpg"), Ordering::Less);
        assert_eq!(natural_cmp_str("img10.jpg", "img2.jpg"), Ordering::Greater);
        assert_eq!(natural_cmp_str("img2.jpg", "img2.jpg"), Ordering::Equal);
    }

    #[test]
    fn case_is_ignored() {
        assert_eq!(natural_cmp_str("Apple.png", "apple.png"), Ordering::Equal);
        assert_eq!(natural_cmp_str("apple.png", "Banana.png"), Ordering::Less);
        assert_eq!(
            natural_cmp_str("Banana.png", "apple.png"),
            Ordering::Greater
        );
    }

    #[test]
    fn same_prefix_falls_back_to_path() {
        let a = Path::new("/b/a.jpg");
        let b = Path::new("/a/a.jpg");
        assert_eq!(super::natural_cmp(a, b), Ordering::Greater);
    }

    #[test]
    fn number_runs_do_not_overflow() {
        assert_eq!(
            natural_cmp_str("9999999999999999999999", "2"),
            Ordering::Greater
        );
    }
}
