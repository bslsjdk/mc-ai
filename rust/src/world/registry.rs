//! Registry and tag state synchronized during the vanilla Configuration phase.
//!
//! Registry entry IDs are assigned by the server in packet order. The store
//! keeps both directions so Join Game registry references and chunk palette
//! global IDs can be resolved without repeatedly scanning JSON values.

use std::collections::{HashMap, HashSet};

use serde_json::Value;
use thiserror::Error;

/// One entry from a Registry Data packet.
#[derive(Debug, Clone, PartialEq)]
pub struct RegistryEntry {
    pub id: i32,
    pub key: String,
    pub value: Option<Value>,
}

/// One synchronized tag in a registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryTag {
    pub name: String,
    pub entries: Vec<i32>,
}

/// Entries and reverse lookup for one registry.
#[derive(Debug, Clone, Default)]
pub struct Registry {
    entries: Vec<RegistryEntry>,
    by_key: HashMap<String, i32>,
}

impl Registry {
    pub fn entries(&self) -> &[RegistryEntry] {
        &self.entries
    }

    pub fn id_of(&self, key: &str) -> Option<i32> {
        self.by_key.get(key).copied()
    }

    pub fn entry(&self, id: i32) -> Option<&RegistryEntry> {
        usize::try_from(id)
            .ok()
            .and_then(|index| self.entries.get(index))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Dimension properties used to interpret chunk section coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct DimensionInfo {
    pub registry_id: i32,
    pub key: String,
    pub min_y: i32,
    pub height: i32,
    pub logical_height: i32,
    pub coordinate_scale: f64,
    pub has_skylight: bool,
    pub has_ceiling: bool,
    pub ultrawarm: bool,
    pub natural: bool,
    pub effects: Option<String>,
}

/// Errors in server-synchronized registry data.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum RegistryError {
    #[error("registry data packet is missing field {0}")]
    MissingField(&'static str),
    #[error("registry data field {0} has the wrong type")]
    InvalidField(&'static str),
    #[error("registry {registry} contains too many entries: {count}")]
    TooManyEntries { registry: String, count: usize },
    #[error("dimension registry entry {0} is missing required numeric properties")]
    InvalidDimension(String),
    #[error("dimension height must be positive and section aligned: {0}")]
    InvalidDimensionHeight(String),
}

/// All registry/tag/feature-flag data received during Configuration.
#[derive(Debug, Clone, Default)]
pub struct RegistryStore {
    registries: HashMap<String, Registry>,
    tags: HashMap<String, HashMap<String, Vec<i32>>>,
    feature_flags: HashSet<String>,
}

impl RegistryStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply one packet_registry_data payload.
    pub fn apply_registry_data(&mut self, packet: &Value) -> Result<(), RegistryError> {
        let registry_name = packet
            .get("id")
            .and_then(Value::as_str)
            .ok_or(RegistryError::MissingField("id"))?;
        let values = packet
            .get("entries")
            .and_then(Value::as_array)
            .ok_or(RegistryError::MissingField("entries"))?;
        if values.len() > i32::MAX as usize {
            return Err(RegistryError::TooManyEntries {
                registry: registry_name.to_owned(),
                count: values.len(),
            });
        }

        let mut registry = Registry {
            entries: Vec::with_capacity(values.len()),
            by_key: HashMap::with_capacity(values.len()),
        };

        for (index, entry) in values.iter().enumerate() {
            let key = entry
                .get("key")
                .and_then(Value::as_str)
                .ok_or(RegistryError::InvalidField("entries[].key"))?
                .to_owned();
            let value = entry.get("value").filter(|value| !value.is_null()).cloned();
            let id = index as i32;
            registry.by_key.insert(key.clone(), id);
            registry.entries.push(RegistryEntry { id, key, value });
        }

        self.registries.insert(registry_name.to_owned(), registry);
        Ok(())
    }

    /// Apply the packet_tags payload, replacing only registry groups included
    /// in this packet (the normal vanilla initial sync includes all groups).
    pub fn apply_tags(&mut self, packet: &Value) -> Result<(), RegistryError> {
        let groups = packet
            .get("tags")
            .and_then(Value::as_array)
            .ok_or(RegistryError::MissingField("tags"))?;

        for group in groups {
            let registry_name = group
                .get("tagType")
                .and_then(Value::as_str)
                .ok_or(RegistryError::InvalidField("tags[].tagType"))?;
            let values = group
                .get("tags")
                .and_then(Value::as_array)
                .ok_or(RegistryError::InvalidField("tags[].tags"))?;
            let mut tags = HashMap::with_capacity(values.len());
            for tag in values {
                let name = tag
                    .get("tagName")
                    .and_then(Value::as_str)
                    .ok_or(RegistryError::InvalidField("tags[].tags[].tagName"))?
                    .to_owned();
                let entries = tag
                    .get("entries")
                    .and_then(Value::as_array)
                    .ok_or(RegistryError::InvalidField("tags[].tags[].entries"))?
                    .iter()
                    .map(|entry| {
                        entry
                            .as_i64()
                            .and_then(|number| i32::try_from(number).ok())
                            .ok_or(RegistryError::InvalidField("tags[].tags[].entries[]"))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                tags.insert(name, entries);
            }
            self.tags.insert(registry_name.to_owned(), tags);
        }
        Ok(())
    }

    pub fn apply_feature_flags(&mut self, packet: &Value) -> Result<(), RegistryError> {
        let values = packet
            .get("features")
            .and_then(Value::as_array)
            .ok_or(RegistryError::MissingField("features"))?;
        self.feature_flags = values
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .ok_or(RegistryError::InvalidField("features[]"))
            })
            .collect::<Result<_, _>>()?;
        Ok(())
    }

    pub fn registry(&self, name: &str) -> Option<&Registry> {
        self.registries.get(name)
    }

    pub fn registry_id(&self, registry: &str, key: &str) -> Option<i32> {
        self.registry(registry)?.id_of(key)
    }

    pub fn registry_entry(&self, registry: &str, id: i32) -> Option<&RegistryEntry> {
        self.registry(registry)?.entry(id)
    }

    pub fn tag(&self, registry: &str, name: &str) -> Option<&[i32]> {
        self.tags.get(registry)?.get(name).map(Vec::as_slice)
    }

    pub fn has_feature(&self, name: &str) -> bool {
        self.feature_flags.contains(name)
    }

    pub fn feature_flags(&self) -> &HashSet<String> {
        &self.feature_flags
    }

    pub fn registry_count(&self) -> usize {
        self.registries.len()
    }

    /// Resolve a dimension-type registry ID from Join Game's SpawnInfo.
    pub fn dimension(&self, registry_id: i32) -> Result<DimensionInfo, RegistryError> {
        let registry =
            self.registry("minecraft:dimension_type")
                .ok_or(RegistryError::InvalidDimension(
                    "minecraft:dimension_type registry is absent".into(),
                ))?;
        let entry = registry
            .entry(registry_id)
            .ok_or_else(|| RegistryError::InvalidDimension(format!("registry ID {registry_id}")))?;
        let value = entry
            .value
            .as_ref()
            .ok_or_else(|| RegistryError::InvalidDimension(entry.key.clone()))?;

        let min_y = nbt_integer(value, "min_y")
            .ok_or_else(|| RegistryError::InvalidDimension(entry.key.clone()))?;
        let height = nbt_integer(value, "height")
            .ok_or_else(|| RegistryError::InvalidDimension(entry.key.clone()))?;
        let logical_height = nbt_integer(value, "logical_height").unwrap_or(height);
        if height <= 0 || height % 16 != 0 || min_y.rem_euclid(16) != 0 {
            return Err(RegistryError::InvalidDimensionHeight(entry.key.clone()));
        }

        Ok(DimensionInfo {
            registry_id,
            key: entry.key.clone(),
            min_y,
            height,
            logical_height,
            coordinate_scale: nbt_number(value, "coordinate_scale").unwrap_or(1.0),
            has_skylight: nbt_boolean(value, "has_skylight").unwrap_or(false),
            has_ceiling: nbt_boolean(value, "has_ceiling").unwrap_or(false),
            ultrawarm: nbt_boolean(value, "ultrawarm").unwrap_or(false),
            natural: nbt_boolean(value, "natural").unwrap_or(false),
            effects: value
                .get("effects")
                .and_then(Value::as_str)
                .map(str::to_owned),
        })
    }
}

/// Return a scalar NBT field. The network codec's JSON bridge represents
/// typed scalar tags as { "$mcai_nbt": { "type": "...", "value": ... } }.
fn nbt_scalar<'a>(compound: &'a Value, key: &str) -> Option<&'a Value> {
    let field = compound.as_object()?.get(key)?;
    field
        .get("$mcai_nbt")
        .and_then(|tag| tag.get("value"))
        .or(Some(field))
}

fn nbt_integer(compound: &Value, key: &str) -> Option<i32> {
    nbt_scalar(compound, key)?
        .as_i64()
        .and_then(|value| i32::try_from(value).ok())
}

fn nbt_number(compound: &Value, key: &str) -> Option<f64> {
    let field = compound.as_object()?.get(key)?;
    let Some(tag) = field.get("$mcai_nbt") else {
        return field.as_f64();
    };
    let value = tag.get("value")?;
    match tag.get("type")?.as_str()? {
        "float_bits" => value
            .as_u64()
            .and_then(|bits| u32::try_from(bits).ok())
            .map(f32::from_bits)
            .map(f64::from),
        "double_bits" => value.as_u64().map(f64::from_bits),
        _ => value.as_f64(),
    }
}

fn nbt_boolean(compound: &Value, key: &str) -> Option<bool> {
    nbt_scalar(compound, key).and_then(|value| {
        value
            .as_bool()
            .or_else(|| value.as_i64().map(|value| value != 0))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::RegistryStore;

    #[test]
    fn registry_ids_follow_server_entry_order_and_reverse_lookup() {
        let mut store = RegistryStore::new();
        store
            .apply_registry_data(&json!({
                "id": "minecraft:dimension_type",
                "entries": [
                    {"key":"minecraft:overworld","value":{
                        "min_y":{"$mcai_nbt":{"type":"int","value":-64}},
                        "height":{"$mcai_nbt":{"type":"int","value":384}},
                        "logical_height":{"$mcai_nbt":{"type":"int","value":384}},
                        "coordinate_scale":{"$mcai_nbt":{"type":"double_bits","value":4607182418800017408_u64}},
                        "has_skylight":{"$mcai_nbt":{"type":"byte","value":1}},
                        "natural":{"$mcai_nbt":{"type":"byte","value":1}},
                        "effects":"minecraft:overworld"
                    }}
                ]
            }))
            .unwrap();

        assert_eq!(
            store.registry_id("minecraft:dimension_type", "minecraft:overworld"),
            Some(0)
        );
        let dimension = store.dimension(0).unwrap();
        assert_eq!(dimension.min_y, -64);
        assert_eq!(dimension.height, 384);
        assert_eq!(dimension.logical_height, 384);
        assert!(dimension.has_skylight);
        assert!(dimension.natural);
        assert_eq!(dimension.coordinate_scale, 1.0);
    }

    #[test]
    fn tag_groups_and_feature_flags_are_queryable() {
        let mut store = RegistryStore::new();
        store
            .apply_tags(&json!({
                "tags": [{
                    "tagType": "minecraft:block",
                    "tags": [
                        {"tagName":"minecraft:mineable/pickaxe","entries":[1,2,9]},
                        {"tagName":"minecraft:needs_stone_tool","entries":[2]}
                    ]
                }]
            }))
            .unwrap();
        store
            .apply_feature_flags(&json!({"features":["minecraft:vanilla","minecraft:update_1_21"]}))
            .unwrap();

        assert_eq!(
            store.tag("minecraft:block", "minecraft:mineable/pickaxe"),
            Some([1, 2, 9].as_slice())
        );
        assert!(store.has_feature("minecraft:vanilla"));
    }
}
