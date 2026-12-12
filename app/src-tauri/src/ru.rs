//! Russian text helpers for user-facing messages.

/// The form of a word that agrees with `n`: `forms` are for 1, 2-4 and 5+ (`ссылка`,
/// `ссылки`, `ссылок`); 11-14 take the third form.
pub fn plural(n: usize, forms: [&'static str; 3]) -> &'static str {
    let (d, h) = (n % 10, n % 100);
    if d == 1 && h != 11 {
        forms[0]
    } else if (2..=4).contains(&d) && !(12..=14).contains(&h) {
        forms[1]
    } else {
        forms[2]
    }
}

/// `n` with the agreeing noun form: `5 ссылок`.
pub fn count(n: usize, forms: [&'static str; 3]) -> String {
    format!("{n} {}", plural(n, forms))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plural_forms() {
        let f = ["ссылка", "ссылки", "ссылок"];
        let got: Vec<String> = [0, 1, 2, 4, 5, 11, 12, 14, 21, 22, 25, 101, 111]
            .iter()
            .map(|&n| count(n, f))
            .collect();
        assert_eq!(
            got,
            [
                "0 ссылок",
                "1 ссылка",
                "2 ссылки",
                "4 ссылки",
                "5 ссылок",
                "11 ссылок",
                "12 ссылок",
                "14 ссылок",
                "21 ссылка",
                "22 ссылки",
                "25 ссылок",
                "101 ссылка",
                "111 ссылок"
            ]
        );
    }
}
