//! A view's settings, and evaluating one over the library: filter, sort, then group.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::collections::hash_map::Entry;

use serde::{Deserialize, Serialize};

use super::filter::Group;
use super::property::{Mode, PartialDate, Property, Record, Value};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    #[default]
    Asc,
    Desc,
}

impl Direction {
    pub fn flip(self) -> Direction {
        match self {
            Direction::Asc => Direction::Desc,
            Direction::Desc => Direction::Asc,
        }
    }

    fn apply(self, ord: Ordering) -> Ordering {
        match self {
            Direction::Asc => ord,
            Direction::Desc => ord.reverse(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sort {
    pub property: Property,
    pub direction: Direction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupBy {
    pub property: Property,
    pub direction: Direction,
}

/// How an album view lays its albums out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    /// Album cards with their track tables.
    List,
    /// A grid of covers.
    #[default]
    Grid,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub name: String,
    /// Views saved before albums existed list songs.
    #[serde(default)]
    pub mode: Mode,
    /// Album views only.
    #[serde(default)]
    pub layout: Layout,
    #[serde(default)]
    pub filter: Group,
    /// Applied in order; ties fall back to library order.
    #[serde(default)]
    pub sorts: Vec<Sort>,
    #[serde(default)]
    pub group_by: Option<GroupBy>,
    /// The columns song tables show after the title, in order.
    #[serde(default = "default_columns")]
    pub columns: Vec<Property>,
    /// Widths the user dragged columns to; the rest size themselves.
    #[serde(default, with = "saved_widths")]
    pub widths: Widths,
    /// Album grids: the cover width cards aim for, in points; `None` follows
    /// `Views::card_size`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_size: Option<f32>,
    /// Song views: whether rows show their album's cover between the number and the title.
    #[serde(default = "default_covers")]
    pub covers: bool,
}

/// Whether new views, and views saved before the setting existed, show covers in song rows.
fn default_covers() -> bool {
    true
}

/// Album grid card sizes: the width cards aim for, in points. They take the width of the
/// nearest whole number of columns.
pub const CARD_SIZE_MIN: f32 = 120.0;
pub const CARD_SIZE_MAX: f32 = 320.0;
pub const CARD_SIZE_DEFAULT: f32 = 168.0;

/// A card size within range; anything not finite is the default.
pub fn clamp_card_size(size: f32) -> f32 {
    if size.is_finite() { size.clamp(CARD_SIZE_MIN, CARD_SIZE_MAX) } else { CARD_SIZE_DEFAULT }
}

/// Column widths set by dragging, in points, by property.
pub type Widths = std::collections::BTreeMap<Property, f32>;

/// JSON object keys must be strings. Keep the original object format for built-in
/// columns, but save pairs when a key includes a custom field's id and cardinality.
pub(super) mod saved_widths {
    use super::{Property, Widths};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(widths: &Widths, s: S) -> Result<S::Ok, S::Error> {
        if widths.keys().any(|c| matches!(c, Property::Custom(_))) {
            s.collect_seq(widths.iter())
        } else {
            widths.serialize(s)
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Widths, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Saved {
            Named(Widths),
            Pairs(Vec<(Property, f32)>),
        }
        Ok(match Saved::deserialize(d)? {
            Saved::Named(widths) => widths,
            Saved::Pairs(pairs) => pairs.into_iter().collect(),
        })
    }
}

/// What a new view's song tables show after the title.
pub fn default_columns() -> Vec<Property> {
    vec![Property::Artist, Property::Album, Property::Duration]
}

impl View {
    pub fn uses(&self, property: Property) -> bool {
        self.columns.contains(&property) || self.filter.uses(property) || self.sorts.iter().any(|s| s.property == property)
            || self.group_by.is_some_and(|g| g.property == property)
    }

    pub fn new(name: impl Into<String>) -> View {
        View { name: name.into(), mode: Mode::Songs, layout: Layout::Grid, filter: Group::default(), sorts: Vec::new(), group_by: None, columns: default_columns(), widths: Widths::new(), card_size: None, covers: default_covers() }
    }

    /// Switches what the view lists, dropping sorts, grouping and conditions on properties
    /// the new mode doesn't have.
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        let keep = Property::for_mode(mode);
        let available = |p| matches!(p, Property::Custom(_)) || keep.contains(&p);
        self.sorts.retain(|s| available(s.property));
        if self.group_by.is_some_and(|g| !available(g.property)) {
            self.group_by = None;
        }
        self.filter.retain_properties(&available);
    }
}

/// One section of a grouped view.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    /// `None` for the songs that have no value for the grouped property.
    pub value: Value,
    pub title: String,
    /// Indices into the records (songs or albums), sorted.
    pub items: Vec<usize>,
}

/// A view evaluated over its records.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Evaluated {
    /// Every matching record, once, in order: sorted, and by section when grouped.
    pub order: Vec<usize>,
    /// Empty when the view isn't grouped.
    pub sections: Vec<Section>,
}

/// Applies `view` and the search `query` (lowercased) to `tracks` (songs or albums), which
/// are in library order.
pub fn evaluate<R: Record>(view: &View, tracks: &[R], query: &str) -> Evaluated {
    evaluate_matching(view, tracks, |r| r.matches(query))
}

/// Applies `view` and the view search `words` (lowercased) to `tracks`, which are in library
/// order. The search matches the title and `view`'s columns, see [`matches_fields`].
pub fn evaluate_search<R: Record>(view: &View, tracks: &[R], words: &[String]) -> Evaluated {
    evaluate_matching(view, tracks, |r| matches_fields(r, &view.columns, words))
}

/// Whether every word (lowercased) appears in the title or in the text one of `props` shows
/// for `r`. A missing value shows no text, so it matches nothing.
pub fn matches_fields<R: Record>(r: &R, props: &[Property], words: &[String]) -> bool {
    if words.is_empty() {
        return true;
    }
    let fields: Vec<String> = std::iter::once(Property::Title)
        .chain(props.iter().copied())
        .filter_map(|p| {
            let value = r.value(p);
            (!value.is_none()).then(|| p.display(&value).to_lowercase())
        })
        .collect();
    words.iter().all(|word| fields.iter().any(|f| f.contains(word.as_str())))
}

/// Applies `view` and the record test `search` to `tracks`, which are in library order.
pub fn evaluate_matching<R: Record>(view: &View, tracks: &[R], search: impl Fn(&R) -> bool) -> Evaluated {
    let mut matching: Vec<usize> = (0..tracks.len()).filter(|&i| search(&tracks[i]) && view.filter.matches(&tracks[i])).collect();
    if !view.sorts.is_empty() {
        let keys: Vec<Vec<Value>> = matching.iter().map(|&i| view.sorts.iter().map(|s| s.property.value(&tracks[i])).collect()).collect();
        let mut order: Vec<usize> = (0..matching.len()).collect();
        // Stable, so ties keep library order.
        order.sort_by(|&a, &b| {
            view.sorts.iter().enumerate().fold(Ordering::Equal, |ord, (k, sort)| {
                ord.then_with(|| compare_with_none_last(&keys[a][k], &keys[b][k], sort.direction))
            })
        });
        matching = order.into_iter().map(|j| matching[j]).collect();
    }
    let Some(group_by) = view.group_by else {
        return Evaluated { order: matching, sections: Vec::new() };
    };
    let mut sections: Vec<Section> = Vec::new();
    let mut index: HashMap<GroupKey, usize> = HashMap::new();
    for &i in &matching {
        for value in group_by.property.group_keys(&tracks[i]) {
            match index.entry(GroupKey::of(&value)) {
                Entry::Occupied(at) => sections[*at.get()].items.push(i),
                Entry::Vacant(slot) => {
                    slot.insert(sections.len());
                    sections.push(Section { title: group_by.property.group_title(&value), value, items: vec![i] });
                }
            }
        }
    }
    sections.sort_by(|a, b| compare_with_none_last(&a.value, &b.value, group_by.direction));
    // A song in several groups plays once, in its first group.
    let mut seen = vec![false; tracks.len()];
    let order = sections.iter().flat_map(|s| s.items.iter().copied()).filter(|&i| !std::mem::replace(&mut seen[i], true)).collect();
    Evaluated { order, sections }
}

/// What makes two values one group: text ignoring case, numbers by their bits.
#[derive(PartialEq, Eq, Hash)]
enum GroupKey {
    None,
    Text(String),
    Number(u64),
    Date(PartialDate),
}

impl GroupKey {
    fn of(v: &Value) -> GroupKey {
        match v {
            Value::None => GroupKey::None,
            Value::Text(s) => GroupKey::Text(s.to_lowercase()),
            Value::List(items) => GroupKey::Text(items.join("\u{1f}").to_lowercase()),
            Value::Number(n) => GroupKey::Number(n.to_bits()),
            Value::Date(d) => GroupKey::Date(*d),
        }
    }
}

/// Sorts by `direction`, with songs missing the value last either way.
fn compare_with_none_last(a: &Value, b: &Value, direction: Direction) -> Ordering {
    match (a.is_none(), b.is_none()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => direction.apply(a.compare(b)),
    }
}
