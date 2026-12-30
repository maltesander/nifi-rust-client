//! Which versions have which endpoint, parameter and type, prepared for the
//! emitters.

use std::collections::{BTreeMap, HashMap};

use crate::canonical::{CanonicalSpec, VersionSet};
use crate::non_additive_overrides::{NonAdditiveOverride, NonAdditiveOverrides};
use crate::parser::{ApiSpec, Endpoint, Field, QueryParamType, TypeDef};
use crate::version_ranges::VersionRanges;

pub(crate) struct VersionIndex<'a> {
    /// Supported versions, oldest first.
    pub versions: Vec<String>,
    /// The spec of each version, oldest first.
    pub specs: Vec<&'a ApiSpec>,
    pub endpoints: Vec<IndexedEndpoint<'a>>,
    /// The types of each version by name.
    types: Vec<HashMap<&'a str, &'a TypeDef>>,
    /// For each type, the version from which on it has to be available.
    type_since: HashMap<String, usize>,
    overrides: &'a NonAdditiveOverrides,
}

pub(crate) struct IndexedEndpoint<'a> {
    pub tag: &'a str,
    /// The endpoint as the newest version that has it declares it, with the query
    /// parameters that only older versions have at the end.
    pub endpoint: Endpoint,
    pub ranges: VersionRanges,
    /// Ranges of the query parameters that not every version of the endpoint has,
    /// by name in the URL.
    pub query_param_ranges: BTreeMap<String, VersionRanges>,
    /// The versions that have the endpoint, as a line of documentation. `None` if
    /// all of them do.
    pub version_line: Option<String>,
}

impl<'a> VersionIndex<'a> {
    pub fn new(canonical: &'a CanonicalSpec, overrides: &'a NonAdditiveOverrides) -> Self {
        let (versions, specs): (Vec<String>, Vec<&ApiSpec>) = canonical
            .specs_oldest_first()
            .into_iter()
            .map(|(version, spec)| (version.to_string(), spec))
            .unzip();
        let types = specs
            .iter()
            .map(|spec| {
                spec.all_types
                    .iter()
                    .map(|t| (t.name.as_str(), t))
                    .collect()
            })
            .collect();
        let mut index = Self {
            versions,
            types,
            specs,
            endpoints: Vec::new(),
            type_since: HashMap::new(),
            overrides,
        };
        for (key, endpoint) in &canonical.endpoints {
            let declared: Vec<(&str, &Endpoint)> = index
                .versions
                .iter()
                .zip(&index.specs)
                .filter_map(|(version, spec)| {
                    let (endpoint, _) = spec.find_endpoint(&key.method, &key.path)?;
                    Some((version.as_str(), endpoint))
                })
                .collect();
            let indexed = index.index_endpoint(&endpoint.tag, &endpoint.versions, &declared);
            index.endpoints.push(indexed);
        }
        index.type_since = index.types_since(canonical);
        index
    }

    pub fn ranges(&self, set: &VersionSet) -> VersionRanges {
        VersionRanges::new(set, &self.versions)
    }

    /// The versions for whose position `has` is true.
    pub fn ranges_where(&self, has: impl Fn(usize) -> bool) -> VersionRanges {
        let mut set = VersionSet::new();
        for (position, version) in self.versions.iter().enumerate() {
            if has(position) {
                set.insert(version);
            }
        }
        self.ranges(&set)
    }

    /// A type as the version at the given position declares it.
    pub fn find_type(&self, version: usize, name: &str) -> Option<&'a TypeDef> {
        self.types[version].get(name).copied()
    }

    /// A field, by its Rust name, as the version at the given position declares it.
    pub fn find_field(&self, version: usize, type_name: &str, field: &str) -> Option<&'a Field> {
        self.find_type(version, type_name)?
            .fields
            .iter()
            .find(|f| f.rust_name == field)
    }

    /// Position of the first version that has the item.
    pub fn since(&self, ranges: &VersionRanges) -> usize {
        let since = &ranges.0.first().expect("no version has this item").since;
        self.versions
            .iter()
            .position(|v| v == since)
            .expect("ranges only contain supported versions")
    }

    /// Position of the version from which on a type has to be available.
    pub fn type_since(&self, name: &str) -> usize {
        self.type_since.get(name).copied().unwrap_or(0)
    }

    /// The `#[cfg]` line for an item that exists since the version at `since`.
    /// Empty if the oldest version has it.
    pub fn gate(&self, since: usize) -> String {
        match self.feature(since) {
            Some(feature) => format!("#[cfg(feature = \"{feature}\")]\n"),
            None => String::new(),
        }
    }

    pub fn feature(&self, since: usize) -> Option<String> {
        (since > 0).then(|| crate::util::version_to_feature(&self.versions[since]))
    }

    /// The name that `find` picks from the approved entry for a removal.
    pub fn replacement<'s>(
        &'s self,
        find: impl Fn(&'s NonAdditiveOverride) -> Option<&'s str>,
    ) -> Option<&'s str> {
        self.overrides.iter().find_map(find)
    }

    fn index_endpoint(
        &self,
        tag: &'a str,
        versions: &VersionSet,
        declared: &[(&str, &Endpoint)],
    ) -> IndexedEndpoint<'a> {
        let (_, newest) = declared.last().expect("an indexed endpoint has a spec");
        let mut endpoint = (*newest).clone();
        // The documentation starts with the summary.
        if endpoint.doc.is_none() {
            let call = format!("`{} {}`", endpoint.method.as_str(), endpoint.path);
            endpoint.doc = Some(call);
        }
        let mut param_versions: BTreeMap<String, VersionSet> = BTreeMap::new();
        for (version, older) in declared.iter().rev() {
            for param in &older.query_params {
                param_versions
                    .entry(param.name.clone())
                    .or_default()
                    .insert(version);
                if !endpoint.query_params.iter().any(|p| p.name == param.name) {
                    endpoint.query_params.push(param.clone());
                }
            }
        }
        // Every value that some version accepts can be sent.
        for param in &mut endpoint.query_params {
            let QueryParamType::Enum(values) = &mut param.ty else {
                continue;
            };
            for (_, older) in declared.iter().rev() {
                let same = older.query_params.iter().find(|p| p.name == param.name);
                if let Some(QueryParamType::Enum(older)) = same.map(|p| &p.ty) {
                    let missing: Vec<_> = older.iter().filter(|v| !values.contains(v)).collect();
                    values.extend(missing.into_iter().cloned());
                }
            }
        }
        // A parameter that some version does not have or require must be possible to
        // leave out.
        for param in &mut endpoint.query_params {
            param.required = declared.iter().all(|(_, ep)| {
                ep.query_params
                    .iter()
                    .any(|p| p.name == param.name && p.required)
            });
        }
        param_versions.retain(|_, set| set != versions);

        let ranges = self.ranges(versions);
        let query_param_ranges: BTreeMap<String, VersionRanges> = param_versions
            .into_iter()
            .map(|(name, set)| (name, self.ranges(&set)))
            .collect();

        let replaced_by = self.replacement(|entry| match entry {
            NonAdditiveOverride::EndpointRemoved {
                method,
                path,
                replaced_by,
                ..
            } if *method == endpoint.method && *path == endpoint.path => replaced_by.as_deref(),
            _ => None,
        });
        let version_line = ranges.doc(&self.versions, replaced_by);
        if let Some(line) = version_line.clone() {
            endpoint.description = Some(match endpoint.description.take() {
                Some(description) => format!("{line}\n\n{description}"),
                None => line,
            });
        }
        for param in &mut endpoint.query_params {
            let Some(ranges) = query_param_ranges.get(&param.name) else {
                continue;
            };
            let replaced_by = self.replacement(|entry| match entry {
                NonAdditiveOverride::QueryParamRemoved {
                    method,
                    path,
                    param: name,
                    replaced_by,
                    ..
                } if *method == endpoint.method
                    && *path == endpoint.path
                    && *name == param.name =>
                {
                    replaced_by.as_deref()
                }
                _ => None,
            });
            param.doc =
                with_version_line(param.doc.take(), ranges.doc(&self.versions, replaced_by));
        }

        IndexedEndpoint {
            tag,
            endpoint,
            ranges,
            query_param_ranges,
            version_line,
        }
    }

    /// A type has to exist as soon as a method signature names it. This can be
    /// before NiFi had it: a parameter that came later is part of the signature
    /// with every feature, and so is its enum.
    fn types_since(&self, canonical: &CanonicalSpec) -> HashMap<String, usize> {
        let mut since: HashMap<String, usize> = canonical
            .types
            .iter()
            .map(|(name, ty)| (name.clone(), self.since(&self.ranges(&ty.versions))))
            .collect();
        for indexed in &self.endpoints {
            let endpoint = &indexed.endpoint;
            let endpoint_since = self.since(&indexed.ranges);
            let named = [
                &endpoint.request_type,
                &endpoint.response_type,
                &endpoint.response_inner,
            ]
            .into_iter()
            .chain(endpoint.query_params.iter().map(|p| &p.enum_type_name))
            .flatten();
            for name in named {
                if let Some(type_since) = since.get_mut(name) {
                    *type_since = endpoint_since.min(*type_since);
                }
            }
        }
        since
    }
}

/// Add the line about the versions to the documentation of an item.
pub(crate) fn with_version_line(doc: Option<String>, line: Option<String>) -> Option<String> {
    match (doc, line) {
        (Some(doc), Some(line)) => {
            let doc = doc.trim_end();
            let stop = if doc.ends_with(['.', '!', '?']) {
                ""
            } else {
                "."
            };
            Some(format!("{doc}{stop} {line}"))
        }
        (doc, line) => doc.or(line),
    }
}
