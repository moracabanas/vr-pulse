use vr_pulse_core::catalog::TargetKind;
use vr_pulse_core::i18n::{Locale, Strings};

const BYTES_PER_MB: f64 = 1_048_576.0;
const MB_PER_GB: f64 = 1024.0;

pub fn one_decimal(value: f64, locale: Locale) -> String {
    let text = format!("{value:.1}");
    match locale {
        Locale::Es => text.replace('.', ","),
        Locale::En => text,
    }
}

pub fn memory(bytes: u64, locale: Locale) -> Option<String> {
    if bytes == 0 {
        return None;
    }
    let megabytes = (bytes as f64 / BYTES_PER_MB).round().max(1.0);
    if megabytes >= MB_PER_GB {
        let gigabytes = bytes as f64 / BYTES_PER_MB / MB_PER_GB;
        Some(format!("{} GB", one_decimal(gigabytes, locale)))
    } else {
        Some(format!("{megabytes:.0} MB"))
    }
}

pub fn kind_and_id(kind: TargetKind, id: &str, strings: &Strings) -> String {
    let kind_label = match kind {
        TargetKind::App => strings.kind_app,
        TargetKind::Service => strings.kind_service,
    };
    format!("{kind_label} · {id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1024 * 1024;

    #[test]
    fn memory_uses_the_decimal_mark_of_each_language() {
        for (bytes, es, en) in [
            (17 * MB, "17 MB", "17 MB"),
            (1126 * MB, "1,1 GB", "1.1 GB"),
            (12 * 1024 * MB, "12,0 GB", "12.0 GB"),
            (1023 * MB + MB / 2, "1,0 GB", "1.0 GB"),
            (1023 * MB, "1023 MB", "1023 MB"),
            (1, "1 MB", "1 MB"),
        ] {
            assert_eq!(memory(bytes, Locale::Es).as_deref(), Some(es));
            assert_eq!(memory(bytes, Locale::En).as_deref(), Some(en));
        }
        assert_eq!(memory(0, Locale::Es), None);
    }
}
