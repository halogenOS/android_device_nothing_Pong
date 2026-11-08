// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! Number attributes that kernel drivers expose in sysfs.

use std::fs;

use crate::error::Error;

/// How a driver prints the number contained in an attribute.
#[derive(Clone, Copy)]
enum Radix {
    /// `%d`.
    Decimal,
    /// `0x%x`.
    Hexadecimal,
}

/// A sysfs attribute that contains a number.
pub struct Attribute {
    path: &'static str,
    radix: Radix,
}

impl Attribute {
    /// An attribute printed by its driver as a decimal number.
    pub const fn decimal(path: &'static str) -> Self {
        Self { path, radix: Radix::Decimal }
    }

    /// An attribute printed by its driver as a hexadecimal number with a `0x` prefix.
    pub const fn hexadecimal(path: &'static str) -> Self {
        Self { path, radix: Radix::Hexadecimal }
    }

    pub const fn path(&self) -> &'static str {
        self.path
    }

    pub fn read(&self) -> Result<i32, Error> {
        let text = fs::read_to_string(self.path)
            .map_err(|error| Error::ReadAttribute(self.path, error))?;
        let text = text.trim();
        let parse = |error| Error::ParseAttribute(self.path, error);
        match self.radix {
            Radix::Decimal => text.parse().map_err(parse),
            Radix::Hexadecimal => {
                let digits = text.strip_prefix("0x").ok_or(Error::MissingHexPrefix(self.path))?;
                let value = u32::from_str_radix(digits, 16).map_err(parse)?;
                i32::try_from(value).map_err(|error| Error::HexOutOfRange(self.path, error))
            }
        }
    }

    /// Writes `value` in decimal.
    pub fn write(&self, value: i32) -> Result<(), Error> {
        fs::write(self.path, value.to_string())
            .map_err(|error| Error::WriteAttribute(self.path, error))
    }
}

/// Attribute files for tests.
#[cfg(test)]
pub mod fixture {
    use std::{env, fs, path::PathBuf, process};

    /// A file at a path named after the test, removed when the fixture is dropped.
    pub struct AttributeFile(pub &'static str);

    impl AttributeFile {
        /// A file that contains `text`.
        pub fn new(name: &str, text: &str) -> Self {
            let file = Self::absent(name);
            fs::write(file.0, text).unwrap();
            file
        }

        /// A path at which no file exists until the test writes one.
        pub fn absent(name: &str) -> Self {
            let path: PathBuf = env::temp_dir().join(format!("{name}-{}", process::id()));
            Self(String::leak(path.to_str().unwrap().to_owned()))
        }

        pub fn text(&self) -> String {
            fs::read_to_string(self.0).unwrap()
        }
    }

    impl Drop for AttributeFile {
        fn drop(&mut self) {
            let _absent = fs::remove_file(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{fixture::AttributeFile, Attribute};
    use crate::error::Error;

    #[test]
    fn reads_the_number_in_the_radix_printed_by_its_driver() {
        let decimal = AttributeFile::new("decimal", "1\n");
        let hexadecimal = AttributeFile::new("hexadecimal", "0x1\n");
        assert_eq!(Attribute::decimal(decimal.0).read().unwrap(), 1);
        assert_eq!(Attribute::hexadecimal(hexadecimal.0).read().unwrap(), 1);
    }

    #[test]
    fn reads_only_the_form_printed_by_its_driver() {
        let hexadecimal = AttributeFile::new("misread-hexadecimal", "0x1\n");
        let unprefixed = AttributeFile::new("unprefixed", "1\n");
        assert!(matches!(Attribute::decimal(hexadecimal.0).read(), Err(Error::ParseAttribute(..))));
        assert!(matches!(
            Attribute::hexadecimal(unprefixed.0).read(),
            Err(Error::MissingHexPrefix(_))
        ));
    }
}
