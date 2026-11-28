//! `penix-plist-equal DOMAIN_PLIST KEY VALUE_PLIST` exits 0 when the property
//! list file `DOMAIN_PLIST` (a `defaults export`) holds exactly the value
//! `VALUE_PLIST` (one value as a property list, as `defaults write` takes it)
//! under `KEY`, and 1 otherwise, including when either side does not parse.

use std::process::ExitCode;

fn equal(domain: &str, key: &str, value: &str) -> Option<bool> {
    let domain = plist::Value::from_file(domain).ok()?;
    let current = domain.as_dictionary()?.get(key)?;
    let wanted = plist::Value::from_reader_xml(value.as_bytes()).ok()?;
    Some(*current == wanted)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [domain, key, value] if equal(domain, key, value) == Some(true) => ExitCode::SUCCESS,
        [_, _, _] => ExitCode::from(1),
        _ => {
            eprintln!("usage: penix-plist-equal DOMAIN_PLIST KEY VALUE_PLIST");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::equal;

    const DOMAIN: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>flag</key><true/>
<key>size</key><integer>48</integer>
<key>scale</key><real>1.5</real>
<key>apps</key><array><dict><key>b</key><string>2</string><key>a</key><string>1</string></dict></array>
</dict></plist>"#;

    fn value(xml: &str) -> String {
        format!(r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0">{xml}</plist>"#)
    }

    #[test]
    fn values_compare_as_data_not_text() {
        let file =
            std::env::temp_dir().join(format!("penix-plist-test-{}.plist", std::process::id()));
        std::fs::write(&file, DOMAIN).unwrap();
        let path = file.to_str().unwrap();
        assert_eq!(equal(path, "flag", &value("<true/>")), Some(true));
        assert_eq!(equal(path, "flag", &value("<false/>")), Some(false));
        assert_eq!(
            equal(path, "size", &value("<integer>48</integer>")),
            Some(true)
        );
        assert_eq!(equal(path, "size", &value("<real>48</real>")), Some(false));
        assert_eq!(equal(path, "scale", &value("<real>1.5</real>")), Some(true));
        assert_eq!(
            equal(
                path,
                "apps",
                &value(
                    "<array><dict><key>a</key><string>1</string><key>b</key><string>2</string></dict></array>"
                )
            ),
            Some(true)
        );
        assert_eq!(equal(path, "missing", &value("<true/>")), None);
        assert_eq!(equal(path, "flag", "not a plist"), None);
        std::fs::remove_file(file).unwrap();
    }
}
