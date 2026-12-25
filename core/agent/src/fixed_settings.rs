//! Closed, flat, Timem-owned JSON settings. The caller owns the write lease.
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

type Fields = Map<String, Value>;
const LIMIT: u64 = 256 * 1024;
const META: &str = "_meta";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    schema_version: u32,
    defaults: Fields,
}

// Reject duplicate keys, including repeated top-level `_meta` declarations.
fn unique_fields<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Fields, D::Error> {
    struct Unique;
    impl<'de> serde::de::Visitor<'de> for Unique {
        type Value = Fields;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("unique settings keys")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Fields, A::Error> {
            let mut fields = Fields::new();
            while let Some((key, value)) = map.next_entry::<String, Value>()? {
                if fields.insert(key, value).is_some() {
                    return Err(serde::de::Error::custom("duplicate key"));
                }
            }
            Ok(fields)
        }
    }
    de.deserialize_map(Unique)
}

/// Complete serialized defaults define the supported keys. Never omit nulls.
pub trait FixedSchema: Serialize + DeserializeOwned {
    const VERSION: u32;
    const ALIASES: &'static [(&'static str, &'static str)] = &[];
    fn validate(&self) -> Result<(), String>;
}

#[derive(Clone, Debug)]
pub struct FixedSettings<T> {
    value: T,
    path: PathBuf,
    original: Option<Arc<[u8]>>,
    generated: Arc<Fields>,
    migration: bool,
}

impl<T> std::ops::Deref for FixedSettings<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value
    }
}
impl<T> std::ops::DerefMut for FixedSettings<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.value
    }
}

fn read(path: &Path) -> Result<Option<Arc<[u8]>>, String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Ok(m) if m.is_file() && m.len() <= LIMIT => (),
        _ => return Err("settings_read_failed".into()),
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|_| "settings_read_failed")?;
    if bytes.len() as u64 > LIMIT {
        return Err("settings_too_large".into());
    }
    Ok(Some(bytes.into()))
}

fn fields(value: &impl Serialize) -> Result<Fields, String> {
    match serde_json::to_value(value) {
        Ok(Value::Object(map)) if !map.contains_key(META) => Ok(map),
        _ => Err("settings_serialize_failed".into()),
    }
}

impl<T: FixedSchema> FixedSettings<T> {
    /// Read and validate only. Commit separately after acquiring ownership.
    pub fn load(path: PathBuf, defaults: T) -> Result<Self, String> {
        if T::VERSION == 0 {
            return Err("settings_invalid_schema".into());
        }
        defaults.validate()?;
        let mut values = fields(&defaults)?;
        let original = read(&path)?;
        let mut disk: Fields = match &original {
            Some(bytes) => {
                let mut de = serde_json::Deserializer::from_slice(bytes);
                let fields = unique_fields(&mut de).map_err(|_| "settings_parse_failed")?;
                de.end().map_err(|_| "settings_parse_failed")?;
                fields
            }
            None => Fields::new(),
        };
        let mut previous = Fields::new();
        let mut migration = true;
        if let Some(meta) = disk.remove(META) {
            if meta["schema_version"]
                .as_u64()
                .is_some_and(|v| v > u64::from(T::VERSION))
            {
                return Err("settings_newer_schema".into());
            }
            let meta: Metadata =
                serde_json::from_value(meta).map_err(|_| "settings_invalid_metadata")?;
            if meta.schema_version == 0 {
                return Err("settings_invalid_metadata".into());
            }
            previous = meta.defaults;
            migration = meta.schema_version != T::VERSION;
        }
        for &(old, new) in T::ALIASES {
            if let Some(value) = disk.remove(old) {
                if !values.contains_key(new) || disk.insert(new.into(), value).is_some() {
                    return Err("settings_alias_conflict".into());
                }
                previous.remove(new);
                if let Some(default) = previous.remove(old) {
                    previous.insert(new.into(), default);
                }
                migration = true;
            }
        }
        let mut generated = Fields::new();
        migration |= values.keys().any(|key| !disk.contains_key(key));
        for (key, default) in &mut values {
            match disk.remove(key) {
                Some(saved) if previous.get(key) != Some(&saved) => *default = saved,
                _ => {
                    generated.insert(key.clone(), default.clone());
                }
            }
        }
        migration |= !disk.is_empty() || generated != previous;
        let value: T =
            serde_json::from_value(Value::Object(values)).map_err(|_| "settings_parse_failed")?;
        value.validate()?;
        Ok(Self {
            value,
            path,
            original,
            generated: Arc::new(generated),
            migration,
        })
    }

    /// A deliberate choice remains explicit even when equal to today's default.
    pub fn mark_explicit(&mut self, key: &str) {
        Arc::make_mut(&mut self.generated).remove(key);
    }

    pub fn check_current(&self) -> Result<(), String> {
        if read(&self.path)? != self.original {
            return Err("settings_changed_on_disk".into());
        }
        Ok(())
    }

    /// Returns whether an atomic replacement was needed. One bounded backup per file.
    pub fn commit(&mut self) -> Result<bool, String> {
        self.value.validate()?;
        let mut values = fields(&self.value)?;
        Arc::make_mut(&mut self.generated).retain(|k, v| values.get(k) == Some(v));
        let meta = Metadata {
            schema_version: T::VERSION,
            defaults: (*self.generated).clone(),
        };
        values.insert(
            META.into(),
            serde_json::to_value(meta).map_err(|_| "settings_serialize_failed")?,
        );
        self.check_current()?;
        if !self.migration
            && self.original.as_ref().is_some_and(|old| {
                serde_json::from_slice::<Fields>(old).is_ok_and(|prior| prior == values)
            })
        {
            return Ok(false);
        }
        let mut bytes =
            serde_json::to_vec_pretty(&values).map_err(|_| "settings_serialize_failed")?;
        bytes.push(b'\n');
        if bytes.len() as u64 > LIMIT {
            return Err("settings_too_large".into());
        }
        if let Some(old) = &self.original {
            if self.migration {
                let mut backup = self.path.as_os_str().to_owned();
                backup.push(".bak");
                crate::atomic_write_file(Path::new(&backup), old)
                    .map_err(|_| "settings_backup_failed")?;
                self.check_current()?;
            }
        }
        crate::atomic_write_file(&self.path, &bytes).map_err(|_| "settings_write_failed")?;
        self.original = Some(bytes.into());
        self.migration = false;
        Ok(true)
    }
}
