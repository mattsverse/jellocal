//! How a library's items are sorted and filtered. The choice is sent as `/Items` query
//! parameters, so the server sorts and filters and paging works as before.

use super::BaseItem;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// What a library holds, which decides the sorts and filters it offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Library {
    Movies,
    Shows,
    Music,
    /// Home videos, music videos, books, collections, playlists, mixed content.
    Other,
}

impl Library {
    /// The kind of library `folder` is the top of; `None` for any other folder. Series, seasons,
    /// albums and playlists keep their fixed order, and other folders their names'.
    pub fn of(folder: &BaseItem) -> Option<Self> {
        match folder.collection_type.as_deref() {
            Some("movies") => Some(Self::Movies),
            Some("tvshows") => Some(Self::Shows),
            Some("music") => Some(Self::Music),
            // Channels and recordings aren't listed through `/Items`.
            Some("livetv") => None,
            Some(_) => Some(Self::Other),
            // A library of mixed content has no collection type.
            None if folder.kind == "CollectionFolder" => Some(Self::Other),
            None => None,
        }
    }

    /// The sorts offered, in the order the menu lists them.
    pub const fn sorts(self) -> &'static [Sort] {
        use Sort::{
            CommunityRating, CriticRating, DateAdded, DatePlayed, Name, Random, ReleaseDate,
            Runtime, Year,
        };
        match self {
            Self::Movies => &[
                Name,
                DateAdded,
                ReleaseDate,
                Year,
                CommunityRating,
                CriticRating,
                Runtime,
                DatePlayed,
                Random,
            ],
            Self::Shows => &[
                Name,
                DateAdded,
                ReleaseDate,
                Year,
                CommunityRating,
                DatePlayed,
                Random,
            ],
            // An album's own date played isn't touched by playing its tracks.
            Self::Music => &[
                Name,
                DateAdded,
                ReleaseDate,
                Year,
                CommunityRating,
                Runtime,
                Random,
            ],
            Self::Other => &[
                Name,
                DateAdded,
                ReleaseDate,
                Year,
                Runtime,
                DatePlayed,
                Random,
            ],
        }
    }

    /// The watched states it can be narrowed to; none for music, whose albums are rarely
    /// "played" as a whole. A series has nothing to resume itself, only its episodes.
    pub const fn statuses(self) -> &'static [Status] {
        match self {
            Self::Movies | Self::Other => &[Status::Unplayed, Status::Played, Status::Resumable],
            Self::Shows => &[Status::Unplayed, Status::Played],
            Self::Music => &[],
        }
    }

    /// Whether it can be narrowed to genres and years (and ratings, where it has them). Only
    /// libraries listed recursively: `/Items/Filters` looks inside subfolders, so in a library
    /// listed a folder at a time it would offer values the listing can't match.
    pub const fn has_lists(self) -> bool {
        self.item_type().is_some()
    }

    /// Whether it can be narrowed to parental ratings (PG-13, TV-MA...), which only films and
    /// shows have.
    pub const fn has_ratings(self) -> bool {
        matches!(self, Self::Movies | Self::Shows)
    }

    /// The item type it lists, for libraries listed recursively.
    pub const fn item_type(self) -> Option<&'static str> {
        match self {
            Self::Movies => Some("Movie"),
            Self::Shows => Some("Series"),
            Self::Music => Some("MusicAlbum"),
            Self::Other => None,
        }
    }
}

/// What a library is sorted by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    #[default]
    Name,
    DateAdded,
    ReleaseDate,
    Year,
    CommunityRating,
    CriticRating,
    Runtime,
    DatePlayed,
    Random,
}

impl Sort {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::DateAdded => "Date added",
            Self::ReleaseDate => "Release date",
            Self::Year => "Year",
            Self::CommunityRating => "Community rating",
            Self::CriticRating => "Critic rating",
            Self::Runtime => "Runtime",
            Self::DatePlayed => "Date played",
            Self::Random => "Random",
        }
    }

    /// Jellyfin's `sortBy` in `library`, with the name after it so equal values keep a steady
    /// order between pages. A series is played through its episodes, which its own date played
    /// doesn't follow.
    const fn sort_by(self, library: Library) -> &'static str {
        match self {
            Self::DatePlayed if matches!(library, Library::Shows) => "SeriesDatePlayed,SortName",
            Self::Name => "SortName",
            Self::DateAdded => "DateCreated,SortName",
            Self::ReleaseDate => "PremiereDate,ProductionYear,SortName",
            Self::Year => "ProductionYear,PremiereDate,SortName",
            Self::CommunityRating => "CommunityRating,SortName",
            Self::CriticRating => "CriticRating,SortName",
            Self::Runtime => "Runtime,SortName",
            Self::DatePlayed => "DatePlayed,SortName",
            Self::Random => "Random",
        }
    }

    /// The direction a sort starts in when picked: names A to Z, and the newest, highest rated,
    /// longest and most recently played first.
    pub const fn starts_descending(self) -> bool {
        !matches!(self, Self::Name | Self::Random)
    }

    /// What ascending and descending mean for this sort, for the menu; `None` for random,
    /// which has no direction.
    pub const fn directions(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Name => Some(("A to Z", "Z to A")),
            Self::DateAdded | Self::ReleaseDate | Self::Year | Self::DatePlayed => {
                Some(("Oldest first", "Newest first"))
            }
            Self::CommunityRating | Self::CriticRating => Some(("Lowest first", "Highest first")),
            Self::Runtime => Some(("Shortest first", "Longest first")),
            Self::Random => None,
        }
    }
}

/// A watched state to narrow a library to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Unplayed,
    Played,
    /// Started and not finished.
    Resumable,
}

impl Status {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Unplayed => "Unplayed",
            Self::Played => "Played",
            Self::Resumable => "In progress",
        }
    }

    /// Jellyfin's name for it in `filters`.
    const fn filter(self) -> &'static str {
        match self {
            Self::Unplayed => "IsUnplayed",
            Self::Played => "IsPlayed",
            Self::Resumable => "IsResumable",
        }
    }
}

/// What a library is narrowed to. Within genres, years and ratings, an item matches any of the
/// ones picked; across them, it must match each.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filters {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub favorites: bool,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub genres: BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub years: BTreeSet<i32>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub ratings: BTreeSet<String>,
}

impl Filters {
    /// How many filters are on: the status and favourites count one each, and each genre, year
    /// and rating picked.
    pub fn count(&self) -> usize {
        usize::from(self.status.is_some())
            + usize::from(self.favorites)
            + self.genres.len()
            + self.years.len()
            + self.ratings.len()
    }

    pub fn is_empty(&self) -> bool {
        self.count() == 0
    }
}

/// How one library is sorted and filtered, remembered for it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    pub sort: Sort,
    pub descending: bool,
    pub filters: Filters,
}

impl View {
    /// This view as `library` offers it: a sort or filter it doesn't have is dropped.
    #[must_use]
    pub fn fitted(mut self, library: Library) -> Self {
        if !library.sorts().contains(&self.sort) {
            self.sort = Sort::Name;
            self.descending = false;
        }
        if self
            .filters
            .status
            .is_some_and(|s| !library.statuses().contains(&s))
        {
            self.filters.status = None;
        }
        if !library.has_lists() {
            self.filters.genres.clear();
            self.filters.years.clear();
        }
        if !library.has_ratings() {
            self.filters.ratings.clear();
        }
        self
    }

    /// Picks `sort`, in the direction it starts in. Picking the one already in use keeps its
    /// direction.
    pub fn choose_sort(&mut self, sort: Sort) {
        if self.sort != sort {
            self.sort = sort;
            self.descending = sort.starts_descending();
        }
    }

    /// Whether what it lists, or their order, changes as things are played: a watched-state
    /// filter, or the date played.
    pub fn follows_playback(&self) -> bool {
        self.filters.status.is_some() || self.sort == Sort::DatePlayed
    }

    /// The `/Items` query parameters that sort and filter `library` this way.
    pub fn params(&self, library: Library) -> Vec<(&'static str, String)> {
        let mut q = vec![("sortBy", self.sort.sort_by(library).to_owned())];
        if self.sort != Sort::Random {
            let order = if self.descending {
                "Descending"
            } else {
                "Ascending"
            };
            q.push(("sortOrder", order.to_owned()));
        }
        let f = &self.filters;
        let flags: Vec<&str> = f
            .status
            .map(Status::filter)
            .into_iter()
            .chain(f.favorites.then_some("IsFavorite"))
            .collect();
        if !flags.is_empty() {
            q.push(("filters", flags.join(",")));
        }
        // Jellyfin splits names on `|` (they can hold commas) and numbers on `,`.
        let names = |set: &BTreeSet<String>| set.iter().cloned().collect::<Vec<_>>();
        if !f.genres.is_empty() {
            q.push(("genres", names(&f.genres).join("|")));
        }
        if !f.years.is_empty() {
            let years: Vec<String> = f.years.iter().map(i32::to_string).collect();
            q.push(("years", years.join(",")));
        }
        if !f.ratings.is_empty() {
            q.push(("officialRatings", names(&f.ratings).join("|")));
        }
        q
    }
}

/// The genres, years and parental ratings a library's items have, to filter by
/// (`/Items/Filters`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", default)]
pub struct FilterOptions {
    pub genres: Vec<String>,
    pub years: Vec<i32>,
    pub official_ratings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(collection_type: Option<&str>, kind: &str) -> BaseItem {
        BaseItem {
            id: "lib".into(),
            kind: kind.into(),
            collection_type: collection_type.map(str::to_owned),
            ..BaseItem::default()
        }
    }

    fn param<'a>(q: &'a [(&str, String)], key: &str) -> Option<&'a str> {
        q.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_str())
    }

    #[test]
    fn only_library_roots_sort_and_filter() {
        let movies = library(Some("movies"), "CollectionFolder");
        assert_eq!(Library::of(&movies), Some(Library::Movies));
        assert_eq!(
            Library::of(&library(None, "CollectionFolder")),
            Some(Library::Other),
            "a mixed library has no collection type"
        );
        assert_eq!(Library::of(&library(Some("livetv"), "UserView")), None);
        for kind in [
            "Series",
            "Season",
            "MusicAlbum",
            "Playlist",
            "MusicArtist",
            "Folder",
        ] {
            assert_eq!(Library::of(&library(None, kind)), None, "{kind}");
        }
    }

    #[test]
    fn the_default_is_by_name() {
        let q = View::default().params(Library::Movies);
        assert_eq!(
            q,
            vec![
                ("sortBy", "SortName".to_owned()),
                ("sortOrder", "Ascending".to_owned()),
            ]
        );
    }

    #[test]
    fn filters_become_query_parameters() {
        let view = View {
            sort: Sort::DateAdded,
            descending: true,
            filters: Filters {
                status: Some(Status::Unplayed),
                favorites: true,
                genres: ["Science Fiction".to_owned(), "Drama, Romance".to_owned()].into(),
                years: [1999, 2001].into(),
                ratings: ["PG-13".to_owned(), "R".to_owned()].into(),
            },
        };
        let q = view.params(Library::Movies);
        assert_eq!(param(&q, "sortBy"), Some("DateCreated,SortName"));
        assert_eq!(param(&q, "sortOrder"), Some("Descending"));
        assert_eq!(param(&q, "filters"), Some("IsUnplayed,IsFavorite"));
        assert_eq!(param(&q, "genres"), Some("Drama, Romance|Science Fiction"));
        assert_eq!(param(&q, "years"), Some("1999,2001"));
        assert_eq!(param(&q, "officialRatings"), Some("PG-13|R"));
        assert_eq!(view.filters.count(), 8);
    }

    #[test]
    fn random_has_no_direction() {
        let mut view = View::default();
        view.choose_sort(Sort::Random);
        assert!(!view.descending);
        assert_eq!(
            param(&view.params(Library::Movies), "sortBy"),
            Some("Random")
        );
        assert_eq!(param(&view.params(Library::Movies), "sortOrder"), None);
        assert_eq!(Sort::Random.directions(), None);
    }

    #[test]
    fn shows_sort_by_their_episodes_last_played() {
        let mut view = View::default();
        view.choose_sort(Sort::DatePlayed);
        let by = |library| param(&view.params(library), "sortBy").map(str::to_owned);
        assert_eq!(
            by(Library::Shows).as_deref(),
            Some("SeriesDatePlayed,SortName")
        );
        assert_eq!(by(Library::Movies).as_deref(), Some("DatePlayed,SortName"));
    }

    #[test]
    fn a_new_sort_starts_in_its_natural_direction() {
        let mut view = View::default();
        view.choose_sort(Sort::DateAdded);
        assert!(view.descending, "newest first");
        view.descending = false;
        view.choose_sort(Sort::DateAdded);
        assert!(!view.descending, "picking it again keeps the direction");
        view.choose_sort(Sort::Name);
        assert!(!view.descending, "names A to Z");
    }

    #[test]
    fn a_view_drops_what_its_library_lacks() {
        let view = View {
            sort: Sort::CriticRating,
            descending: true,
            filters: Filters {
                status: Some(Status::Resumable),
                ratings: ["PG".to_owned()].into(),
                genres: ["Jazz".to_owned()].into(),
                ..Filters::default()
            },
        };
        let music = view.clone().fitted(Library::Music);
        assert!(!Library::Music.sorts().contains(&Sort::DatePlayed));
        assert_eq!(music.sort, Sort::Name);
        assert!(!music.descending);
        assert_eq!(music.filters.status, None);
        assert!(music.filters.ratings.is_empty());
        assert_eq!(music.filters.genres.len(), 1, "music has genres");
        assert_eq!(view.clone().fitted(Library::Movies), view);
        assert_eq!(view.clone().fitted(Library::Shows).filters.status, None);
        let other = view.fitted(Library::Other);
        assert!(
            other.filters.genres.is_empty(),
            "a library listed a folder at a time has no genre or year lists"
        );
    }

    #[test]
    fn a_view_saves_compactly_and_reads_from_older_shapes() {
        assert_eq!(
            serde_json::to_string(&View::default()).unwrap(),
            r#"{"sort":"name","descending":false,"filters":{}}"#
        );
        let view: View = serde_json::from_str(r#"{"sort":"year"}"#).unwrap();
        assert_eq!(view.sort, Sort::Year);
        assert!(view.filters.is_empty());
    }

    #[test]
    fn reads_the_filter_options() {
        let options: FilterOptions = serde_json::from_value(serde_json::json!({
            "Genres": ["Action", "Comedy"], "Tags": [], "OfficialRatings": ["PG"],
            "Years": [1994, 2010],
        }))
        .unwrap();
        assert_eq!(options.genres, ["Action", "Comedy"]);
        assert_eq!(options.years, [1994, 2010]);
        assert_eq!(options.official_ratings, ["PG"]);
    }
}
