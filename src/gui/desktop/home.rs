use super::*;
use std::sync::mpsc::{self, Receiver, Sender};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub(in crate::gui) enum HomeCategory {
    #[default]
    Manga,
    Manhwa,
    Manhua,
}

impl HomeCategory {
    fn label(self) -> &'static str {
        match self {
            Self::Manga => "Manga",
            Self::Manhwa => "Manhwa",
            Self::Manhua => "Manhua",
        }
    }

    fn country_code(self) -> &'static str {
        match self {
            Self::Manga => "JP",
            Self::Manhwa => "KR",
            Self::Manhua => "CN",
        }
    }

    const ALL: [Self; 3] = [Self::Manga, Self::Manhwa, Self::Manhua];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub(in crate::gui) enum BrowseSort {
    #[default]
    Popularity,
    Trending,
    Rating,
    Newest,
    Favorites,
    Ongoing,
}

impl BrowseSort {
    fn label(self) -> &'static str {
        match self {
            Self::Popularity => tr("Popülerlik", "Popularity"),
            Self::Trending => tr("Trendler", "Trending"),
            Self::Rating => tr("En Yüksek Puan", "Highest Rated"),
            Self::Newest => tr("En Yeni", "Newest"),
            Self::Favorites => tr("En Çok Favorilenen", "Most Favorites"),
            Self::Ongoing => tr("Devam Eden Popüler", "Ongoing Popular"),
        }
    }

    const ALL: [Self; 6] = [
        Self::Popularity,
        Self::Trending,
        Self::Rating,
        Self::Newest,
        Self::Favorites,
        Self::Ongoing,
    ];
}

#[derive(Clone, Debug)]
pub(in crate::gui) struct HomeItem {
    pub title: String,
    pub alt_title: Option<String>,
    pub cover_url: String,
    pub score: Option<u32>,
    pub category: HomeCategory,
}

#[derive(Clone, Debug, Default)]
pub(in crate::gui) struct CategoryCatalog {
    pub famous: Vec<HomeItem>,
    pub ongoing: Vec<HomeItem>,
    pub trending: Vec<HomeItem>,
    pub newest: Vec<HomeItem>,
}

#[derive(Clone, Debug)]
struct FullCatalogState {
    items: Vec<HomeItem>,
    seen: HashSet<String>,
    next_page: u32,
    has_next: bool,
    loading: bool,
    error: Option<String>,
    generation: u64,
}

impl FullCatalogState {
    fn new(generation: u64) -> Self {
        Self {
            items: Vec::new(),
            seen: HashSet::new(),
            next_page: 1,
            has_next: true,
            loading: false,
            error: None,
            generation,
        }
    }
}

enum CatalogMsg {
    Loaded {
        category: HomeCategory,
        result: Result<CategoryCatalog, String>,
    },
    FullPageLoaded {
        category: HomeCategory,
        sort: BrowseSort,
        generation: u64,
        page: u32,
        result: Result<(Vec<HomeItem>, bool), String>,
    },
    SearchLoaded {
        generation: u64,
        query: String,
        result: Result<Vec<HomeItem>, String>,
    },
    SourceChecked {
        generation: u64,
        source_idx: usize,
        result: Result<Option<SearchResult>, String>,
    },
}

#[derive(Clone)]
enum SourceAvailability {
    Checking,
    Available(SearchResult),
    NotFound,
    Error(String),
}

struct SourcePickerState {
    generation: u64,
    opened_frame: u64,
    item: HomeItem,
    /// `(source_idx, source_display_name, source_pkg, availability)`
    sources: Vec<(usize, String, Option<String>, SourceAvailability)>,
    show_all: bool,
    checked_indices: HashSet<usize>,
    pinned_indices: HashSet<usize>,
}

pub(in crate::gui) struct HomeState {
    pub category: HomeCategory,
    pub full_catalog: Option<(HomeCategory, BrowseSort)>,
    catalogs: HashMap<HomeCategory, CategoryCatalog>,
    full_pages: HashMap<(HomeCategory, BrowseSort), FullCatalogState>,
    full_gen: u64,
    loading: HashSet<HomeCategory>,
    errors: HashMap<HomeCategory, String>,
    tx: Sender<CatalogMsg>,
    rx: Receiver<CatalogMsg>,
    picker: Option<SourcePickerState>,
    picker_gen: u64,
    active_picker_gen: std::sync::Arc<std::sync::atomic::AtomicU64>,
    pub search_query: String,
    search_active_query: Option<String>,
    search_results: Vec<HomeItem>,
    search_loading: bool,
    search_error: Option<String>,
    search_gen: u64,
    pub currently_reading_dismissed_at: Option<u64>,
}

impl Default for HomeState {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            category: HomeCategory::Manga,
            full_catalog: None,
            catalogs: HashMap::new(),
            full_pages: HashMap::new(),
            full_gen: 0,
            loading: HashSet::new(),
            errors: HashMap::new(),
            tx,
            rx,
            picker: None,
            picker_gen: 0,
            active_picker_gen: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            search_query: String::new(),
            search_active_query: None,
            search_results: Vec::new(),
            search_loading: false,
            search_error: None,
            search_gen: 0,
            currently_reading_dismissed_at: None,
        }
    }
}

fn parse_anilist_items(arr: &[serde_json::Value], category: HomeCategory) -> Vec<HomeItem> {
    arr.iter()
        .filter_map(|m| {
            let eng = m
                .pointer("/title/english")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let rom = m
                .pointer("/title/romaji")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let title = eng.or(rom)?.to_string();
            let alt_title = match (eng, rom) {
                (Some(e), Some(r)) if !e.eq_ignore_ascii_case(r) => Some(r.to_string()),
                _ => None,
            };
            let cover_url = m
                .pointer("/coverImage/large")
                .or_else(|| m.pointer("/coverImage/medium"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let score = m
                .pointer("/averageScore")
                .and_then(|v| v.as_u64())
                .map(|s| s as u32);
            Some(HomeItem {
                title,
                alt_title,
                cover_url,
                score,
                category,
            })
        })
        .collect()
}

fn post_anilist(payload: &str) -> Result<serde_json::Value, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(12))
        .timeout_read(std::time::Duration::from_secs(18))
        .build();

    let resp = agent
        .post("https://graphql.anilist.co")
        .set("Content-Type", "application/json")
        .set("Accept", "application/json")
        .set("User-Agent", "ComicHut/0.3.1")
        .send_string(payload)
        .map_err(|e| format!("Network error: {e}"))?;

    let text = resp
        .into_string()
        .map_err(|e| format!("Read error: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("JSON parse error: {e}"))
}

fn fetch_anilist_search(query_text: &str) -> Result<Vec<HomeItem>, String> {
    let query = r#"
query ($search: String) {
  Page(page: 1, perPage: 36) {
    media(type: MANGA, search: $search, isAdult: false, sort: [SEARCH_MATCH, POPULARITY_DESC]) {
      title { english romaji }
      coverImage { large medium }
      averageScore
      countryOfOrigin
    }
  }
}
"#;
    let payload = serde_json::json!({
        "query": query,
        "variables": { "search": query_text }
    })
    .to_string();
    let v = post_anilist(&payload)?;
    let arr = v
        .pointer("/data/Page/media")
        .and_then(|x| x.as_array())
        .ok_or_else(|| "Unexpected AniList search response".to_string())?;
    let mut items = Vec::with_capacity(arr.len());
    for m in arr {
        let country = m
            .get("countryOfOrigin")
            .and_then(|x| x.as_str())
            .unwrap_or("JP");
        let cat = match country {
            "KR" => HomeCategory::Manhwa,
            "CN" | "TW" => HomeCategory::Manhua,
            _ => HomeCategory::Manga,
        };
        if let Some(item) = parse_anilist_items(std::slice::from_ref(m), cat).into_iter().next() {
            items.push(item);
        }
    }
    Ok(items)
}

fn fetch_anilist_catalog(category: HomeCategory) -> Result<CategoryCatalog, String> {
    let country = category.country_code();
    let query = r#"
query ($country: CountryCode) {
  famous: Page(page: 1, perPage: 18) {
    media(type: MANGA, countryOfOrigin: $country, isAdult: false, sort: [POPULARITY_DESC]) {
      title { english romaji }
      coverImage { large medium }
      averageScore
    }
  }
  ongoing: Page(page: 1, perPage: 18) {
    media(type: MANGA, countryOfOrigin: $country, status: RELEASING, isAdult: false, sort: [POPULARITY_DESC]) {
      title { english romaji }
      coverImage { large medium }
      averageScore
    }
  }
  trending: Page(page: 1, perPage: 18) {
    media(type: MANGA, countryOfOrigin: $country, isAdult: false, sort: [TRENDING_DESC, POPULARITY_DESC]) {
      title { english romaji }
      coverImage { large medium }
      averageScore
    }
  }
  newest: Page(page: 1, perPage: 18) {
    media(type: MANGA, countryOfOrigin: $country, isAdult: false, popularity_greater: 150, sort: [START_DATE_DESC]) {
      title { english romaji }
      coverImage { large medium }
      averageScore
    }
  }
}
"#;
    let payload = serde_json::json!({
        "query": query,
        "variables": { "country": country }
    })
    .to_string();

    let val = post_anilist(&payload)?;

    let parse_list = |key: &str| -> Vec<HomeItem> {
        val.pointer(&format!("/data/{key}/media"))
            .and_then(|v| v.as_array())
            .map(|arr| parse_anilist_items(arr, category))
            .unwrap_or_default()
    };

    let catalog = CategoryCatalog {
        famous: parse_list("famous"),
        ongoing: parse_list("ongoing"),
        trending: parse_list("trending"),
        newest: parse_list("newest"),
    };
    if catalog.famous.is_empty()
        && catalog.ongoing.is_empty()
        && catalog.trending.is_empty()
        && catalog.newest.is_empty()
    {
        return Err("Catalog returned no titles.".to_string());
    }
    Ok(catalog)
}

fn fetch_anilist_full_page(
    category: HomeCategory,
    sort: BrowseSort,
    page: u32,
) -> Result<(Vec<HomeItem>, bool), String> {
    let country = category.country_code();
    let media_args = match sort {
        BrowseSort::Popularity => {
            "type: MANGA, countryOfOrigin: $country, isAdult: false, sort: [POPULARITY_DESC]"
        }
        BrowseSort::Trending => {
            "type: MANGA, countryOfOrigin: $country, isAdult: false, sort: [TRENDING_DESC, POPULARITY_DESC]"
        }
        BrowseSort::Rating => {
            "type: MANGA, countryOfOrigin: $country, isAdult: false, popularity_greater: 100, sort: [SCORE_DESC, POPULARITY_DESC]"
        }
        BrowseSort::Newest => {
            "type: MANGA, countryOfOrigin: $country, isAdult: false, popularity_greater: 50, sort: [START_DATE_DESC]"
        }
        BrowseSort::Favorites => {
            "type: MANGA, countryOfOrigin: $country, isAdult: false, sort: [FAVOURITES_DESC]"
        }
        BrowseSort::Ongoing => {
            "type: MANGA, countryOfOrigin: $country, status: RELEASING, isAdult: false, sort: [POPULARITY_DESC]"
        }
    };
    let query = format!(
        r#"
query ($country: CountryCode, $page: Int) {{
  Page(page: $page, perPage: 50) {{
    pageInfo {{ hasNextPage }}
    media({media_args}) {{
      title {{ english romaji }}
      coverImage {{ large medium }}
      averageScore
    }}
  }}
}}
"#
    );
    let payload = serde_json::json!({
        "query": query,
        "variables": { "country": country, "page": page }
    })
    .to_string();

    let val = post_anilist(&payload)?;
    let has_next = val
        .pointer("/data/Page/pageInfo/hasNextPage")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let items = val
        .pointer("/data/Page/media")
        .and_then(|v| v.as_array())
        .map(|arr| parse_anilist_items(arr, category))
        .unwrap_or_default();
    Ok((items, has_next))
}

fn normalize_title(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn pick_best_match(
    results: &[SearchResult],
    title: &str,
    alt_title: Option<&str>,
) -> Option<SearchResult> {
    if results.is_empty() {
        return None;
    }
    let targets: Vec<String> = std::iter::once(title)
        .chain(alt_title)
        .map(normalize_title)
        .filter(|s| !s.is_empty())
        .collect();
    // 1. Exact normalized match
    for r in results {
        let nr = normalize_title(&r.title);
        if targets.iter().any(|t| t == &nr) {
            return Some(r.clone());
        }
    }
    // 2. Substring / prefix match
    for r in results {
        let nr = normalize_title(&r.title);
        if targets
            .iter()
            .any(|t| (t.len() >= 4 && nr.contains(t)) || (nr.len() >= 4 && t.contains(&nr)))
        {
            return Some(r.clone());
        }
    }
    // 3. Token overlap (>= 50% of words match)
    let mut best: Option<(usize, &SearchResult)> = None;
    for r in results {
        let nr = normalize_title(&r.title);
        let r_words: HashSet<&str> = nr.split_whitespace().collect();
        for t in &targets {
            let t_words: Vec<&str> = t.split_whitespace().collect();
            if t_words.is_empty() {
                continue;
            }
            let hits = t_words.iter().filter(|w| r_words.contains(*w)).count();
            if hits * 2 >= t_words.len() && hits > 0 {
                if best.as_ref().map_or(true, |(b, _)| hits > *b) {
                    best = Some((hits, r));
                }
            }
        }
    }
    best.map(|(_, r)| r.clone())
}

impl ReaderApp {
    fn poll_home_messages(&mut self) {
        while let Ok(msg) = self.desktop.home.rx.try_recv() {
            match msg {
                CatalogMsg::Loaded { category, result } => {
                    self.desktop.home.loading.remove(&category);
                    match result {
                        Ok(cat) => {
                            self.desktop.home.errors.remove(&category);
                            self.desktop.home.catalogs.insert(category, cat);
                        }
                        Err(e) => {
                            self.desktop.home.errors.insert(category, e);
                        }
                    }
                }
                CatalogMsg::FullPageLoaded {
                    category,
                    sort,
                    generation,
                    page,
                    result,
                } => {
                    if let Some(state) = self.desktop.home.full_pages.get_mut(&(category, sort)) {
                        if state.generation == generation {
                            state.loading = false;
                            match result {
                                Ok((items, has_next)) => {
                                    state.error = None;
                                    state.has_next = has_next && !items.is_empty();
                                    state.next_page = page + 1;
                                    for item in items {
                                        let key = normalize_title(&item.title);
                                        if state.seen.insert(key) {
                                            state.items.push(item);
                                        }
                                    }
                                }
                                Err(e) => {
                                    state.error = Some(e);
                                }
                            }
                        }
                    }
                }
                CatalogMsg::SearchLoaded {
                    generation,
                    query: _,
                    result,
                } => {
                    if self.desktop.home.search_gen == generation {
                        self.desktop.home.search_loading = false;
                        match result {
                            Ok(items) => {
                                self.desktop.home.search_results = items;
                                self.desktop.home.search_error = None;
                            }
                            Err(e) => {
                                self.desktop.home.search_error = Some(e);
                            }
                        }
                    }
                }
                CatalogMsg::SourceChecked {
                    generation,
                    source_idx,
                    result,
                } => {
                    if let Some(picker) = &mut self.desktop.home.picker {
                        if picker.generation == generation {
                            if let Some(entry) =
                                picker.sources.iter_mut().find(|s| s.0 == source_idx)
                            {
                                entry.3 = match result {
                                    Ok(Some(sr)) => SourceAvailability::Available(sr),
                                    Ok(None) => SourceAvailability::NotFound,
                                    Err(e) => SourceAvailability::Error(e),
                                };
                            }
                        }
                    }
                }
            }
        }
    }

    fn trigger_home_search(&mut self, ctx: &Context) {
        let q = self.desktop.home.search_query.trim().to_string();
        if q.is_empty() {
            self.desktop.home.search_active_query = None;
            self.desktop.home.search_results.clear();
            self.desktop.home.search_loading = false;
            self.desktop.home.search_error = None;
            return;
        }
        self.desktop.home.search_gen += 1;
        let generation = self.desktop.home.search_gen;
        self.desktop.home.search_active_query = Some(q.clone());
        self.desktop.home.search_loading = true;
        self.desktop.home.search_error = None;
        let tx = self.desktop.home.tx.clone();
        let ctx2 = ctx.clone();
        thread::spawn(move || {
            let result = fetch_anilist_search(&q);
            let _ = tx.send(CatalogMsg::SearchLoaded {
                generation,
                query: q,
                result,
            });
            ctx2.request_repaint();
        });
    }

    fn ensure_home_catalog(&mut self, ctx: &Context, category: HomeCategory, force: bool) {
        if !force
            && (self.desktop.home.catalogs.contains_key(&category)
                || self.desktop.home.loading.contains(&category))
        {
            return;
        }
        self.desktop.home.loading.insert(category);
        self.desktop.home.errors.remove(&category);
        let tx = self.desktop.home.tx.clone();
        let ctx2 = ctx.clone();
        thread::spawn(move || {
            let result = fetch_anilist_catalog(category);
            let _ = tx.send(CatalogMsg::Loaded { category, result });
            ctx2.request_repaint();
        });
    }

    fn fetch_next_full_page(
        &mut self,
        ctx: &Context,
        category: HomeCategory,
        sort: BrowseSort,
        reset: bool,
    ) {
        let key = (category, sort);
        if reset {
            self.desktop.home.full_gen += 1;
            let gen = self.desktop.home.full_gen;
            self.desktop
                .home
                .full_pages
                .insert(key, FullCatalogState::new(gen));
        }
        let state = self.desktop.home.full_pages.entry(key).or_insert_with(|| {
            self.desktop.home.full_gen += 1;
            FullCatalogState::new(self.desktop.home.full_gen)
        });
        if state.loading || !state.has_next {
            return;
        }
        state.loading = true;
        state.error = None;
        let page = state.next_page;
        let generation = state.generation;
        let tx = self.desktop.home.tx.clone();
        let ctx2 = ctx.clone();
        thread::spawn(move || {
            let result = fetch_anilist_full_page(category, sort, page);
            let _ = tx.send(CatalogMsg::FullPageLoaded {
                category,
                sort,
                generation,
                page,
                result,
            });
            ctx2.request_repaint();
        });
    }

    fn spawn_home_picker_checks(
        &self,
        ctx: &Context,
        generation: u64,
        item: &HomeItem,
        jobs: Vec<(usize, OnlineSource)>,
    ) {
        if jobs.is_empty() {
            return;
        }
        let job_count = jobs.len();
        let queue = std::sync::Arc::new(std::sync::Mutex::new(std::collections::VecDeque::from(jobs)));
        let active_gen = std::sync::Arc::clone(&self.desktop.home.active_picker_gen);
        let workers = 8usize.min(job_count).max(1);
        for _ in 0..workers {
            let queue = std::sync::Arc::clone(&queue);
            let active_gen = std::sync::Arc::clone(&active_gen);
            let tx = self.desktop.home.tx.clone();
            let ctx2 = ctx.clone();
            let title = item.title.clone();
            let alt = item.alt_title.clone();
            thread::spawn(move || loop {
                if active_gen.load(std::sync::atomic::Ordering::Relaxed) != generation {
                    break;
                }
                let next = queue.lock().ok().and_then(|mut q| q.pop_front());
                let Some((source_idx, source)) = next else {
                    break;
                };
                if active_gen.load(std::sync::atomic::Ordering::Relaxed) != generation {
                    break;
                }
                let mut res = crate::kotatsu_bridge::with_solver_disabled(|| {
                    online_search(&source, &title)
                        .map(|list| pick_best_match(&list, &title, alt.as_deref()))
                });
                if matches!(res, Ok(None))
                    && active_gen.load(std::sync::atomic::Ordering::Relaxed) == generation
                {
                    if let Some(alt_q) = alt.as_deref() {
                        if let Ok(list) = crate::kotatsu_bridge::with_solver_disabled(|| {
                            online_search(&source, alt_q)
                        }) {
                            if let Some(found) = pick_best_match(&list, &title, Some(alt_q)) {
                                res = Ok(Some(found));
                            }
                        }
                    }
                }
                if active_gen.load(std::sync::atomic::Ordering::Relaxed) != generation {
                    break;
                }
                let _ = tx.send(CatalogMsg::SourceChecked {
                    generation,
                    source_idx,
                    result: res,
                });
                ctx2.request_repaint();
            });
        }
    }

    fn open_home_source_picker(&mut self, ctx: &Context, item: HomeItem) {
        self.desktop.home.picker_gen += 1;
        let generation = self.desktop.home.picker_gen;
        self.desktop
            .home
            .active_picker_gen
            .store(generation, std::sync::atomic::Ordering::Relaxed);

        // Start with ONLY pinned sources for the active backend (Tachiyomi first, Kotatsu second).
        let mut pinned_indices: Vec<usize> = Vec::new();
        for (i, s) in self.online_sources.iter().enumerate() {
            if self.source_enabled_by_backend(s) && self.is_source_pinned(s) {
                pinned_indices.push(i);
            }
        }

        let mut entries = Vec::with_capacity(pinned_indices.len());
        let mut jobs = Vec::with_capacity(pinned_indices.len());
        let mut checked_set = HashSet::new();
        let mut pinned_set = HashSet::new();
        for &source_idx in &pinned_indices {
            let Some(source) = self.online_sources.get(source_idx).cloned() else {
                continue;
            };
            let display = display_source_name(&source.name);
            let pkg = match &source.kind {
                OnlineSourceKind::Apk { pkg, .. } => Some(pkg.clone()),
                _ => None,
            };
            entries.push((source_idx, display, pkg, SourceAvailability::Checking));
            checked_set.insert(source_idx);
            pinned_set.insert(source_idx);
            jobs.push((source_idx, source));
        }

        self.spawn_home_picker_checks(ctx, generation, &item, jobs);
        self.desktop.home.picker = Some(SourcePickerState {
            generation,
            opened_frame: ctx.cumulative_pass_nr(),
            item,
            sources: entries,
            show_all: false,
            checked_indices: checked_set,
            pinned_indices: pinned_set,
        });
    }

    fn expand_home_source_picker_all(&mut self, ctx: &Context) {
        let Some((generation, item, already_checked)) = self
            .desktop
            .home
            .picker
            .as_ref()
            .map(|p| (p.generation, p.item.clone(), p.checked_indices.clone()))
        else {
            return;
        };

        let languages = self.settings.reading_languages();
        let mut candidate_indices: Vec<usize> = self
            .online_sources
            .iter()
            .enumerate()
            .filter(|(i, s)| {
                !already_checked.contains(i)
                    && self.source_enabled_by_backend(s)
                    && language_matches(&languages, &s.lang)
            })
            .map(|(i, _)| i)
            .collect();

        if candidate_indices.is_empty() {
            candidate_indices = self
                .online_sources
                .iter()
                .enumerate()
                .filter(|(i, s)| !already_checked.contains(i) && self.source_enabled_by_backend(s))
                .map(|(i, _)| i)
                .collect();
        }

        const KOTATSU_PRIORITY: &[&str] = &[
            "MANGADEX", "MANGAPARK", "MANGAKATANA", "WEEBCENTRAL", "BATO",
            "MANGAFIRE", "COMICK", "ASURASCANS", "FLAMECOMICS", "MANGANELO",
            "MANGAKAKALOT", "MANGAHERE", "MANGAREADER", "MANGASEE", "MANGALIFE",
        ];
        candidate_indices.sort_by_key(|&i| {
            let src = &self.online_sources[i];
            match &src.kind {
                OnlineSourceKind::Apk { .. } | OnlineSourceKind::Script(_) => (0u8, 0usize, src.name.to_lowercase()),
                OnlineSourceKind::Kotatsu { parser_name } => {
                    if let Some(pos) = KOTATSU_PRIORITY.iter().position(|p| p.eq_ignore_ascii_case(parser_name)) {
                        (1u8, pos, src.name.to_lowercase())
                    } else {
                        (2u8, 0usize, src.name.to_lowercase())
                    }
                }
            }
        });

        let mut new_entries = Vec::with_capacity(candidate_indices.len());
        let mut jobs = Vec::with_capacity(candidate_indices.len());
        for source_idx in candidate_indices {
            let Some(source) = self.online_sources.get(source_idx).cloned() else {
                continue;
            };
            let display = display_source_name(&source.name);
            let pkg = match &source.kind {
                OnlineSourceKind::Apk { pkg, .. } => Some(pkg.clone()),
                _ => None,
            };
            new_entries.push((source_idx, display, pkg, SourceAvailability::Checking));
            jobs.push((source_idx, source));
        }

        if let Some(picker) = &mut self.desktop.home.picker {
            picker.show_all = true;
            for (idx, _, _, _) in &new_entries {
                picker.checked_indices.insert(*idx);
            }
            picker.sources.extend(new_entries);
        }
        self.spawn_home_picker_checks(ctx, generation, &item, jobs);
    }

    fn paint_catalog_card(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        p: &Palette,
        rect: Rect,
        cover_h: f32,
        item: &HomeItem,
        id_salt: impl std::hash::Hash,
    ) -> bool {
        let cover = self.url_cover(ctx, &item.cover_url);
        let resp = ui.interact(rect, ui.id().with(id_salt), Sense::click());
        let hovered = resp.hovered();
        let art = Rect::from_min_size(rect.min, vec2(rect.width(), cover_h));
        ui_theme::paint_cover(ui, p, art, cover.as_ref(), &item.title, 10.);
        if hovered {
            ui.painter().rect_stroke(
                art.shrink(0.5),
                10.,
                egui::Stroke::new(2.0_f32, p.primary),
            );
        }
        if let Some(score) = item.score.filter(|&s| s > 0) {
            let badge_text = format!("★ {:.1}", score as f32 / 10.0);
            let badge_rect = Rect::from_min_size(
                art.right_top() + vec2(-54., 8.),
                vec2(46., 20.),
            );
            ui.painter()
                .rect_filled(badge_rect, 6., Color32::from_black_alpha(185));
            ui.painter().text(
                badge_rect.center(),
                Align2::CENTER_CENTER,
                badge_text,
                font_medium(11.5),
                Color32::from_rgb(255, 214, 102),
            );
        }
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = rect.width();
        job.wrap.max_rows = 2;
        job.append(
            &item.title,
            0.0,
            egui::TextFormat {
                font_id: font_medium(13.5),
                color: if hovered { p.primary } else { p.on_surface },
                line_height: Some(17.),
                ..Default::default()
            },
        );
        let galley = ui.painter().layout_job(job);
        ui.painter()
            .galley(egui::pos2(rect.left(), art.bottom() + 7.), galley, p.on_surface);

        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(&item.title)
            .clicked()
    }

    pub(in crate::gui) fn home_screen(&mut self, ui: &mut Ui, ctx: &Context) {
        self.poll_home_messages();
        let p = self.pal();

        if let Some((cat, sort)) = self.desktop.home.full_catalog {
            self.home_full_catalog_screen(ui, ctx, &p, cat, sort);
            self.home_source_picker_modal(ctx, &p);
            return;
        }

        let category = self.desktop.home.category;
        self.ensure_home_catalog(ctx, category, false);

        let mut clicked_item: Option<HomeItem> = None;
        let mut switch_category: Option<HomeCategory> = None;
        let mut open_more: Option<(HomeCategory, BrowseSort)> = None;
        let mut refresh_now = false;

        let rect = ui.available_rect_before_wrap();
        let pad_x = ((rect.width() - 1220.) / 2.).max(24.);
        let content_rect = Rect::from_min_max(
            egui::pos2(rect.left() + pad_x, rect.top() + 18.),
            egui::pos2(rect.right() - pad_x, rect.bottom()),
        );
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(content_rect));

        let mut submit_search = false;
        let mut clear_search = false;
        let focus_search = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F));

        // Top header: "Home" + Manga / Manhwa / Manhua tabs + Search bar + More + Refresh
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(tr("Ana Sayfa", "Home"))
                    .font(font_bold(26.))
                    .color(p.on_surface),
            );
            ui.add_space(18.);
            for cat in HomeCategory::ALL {
                if tab(
                    ui,
                    &p,
                    cat.label(),
                    cat == category && self.desktop.home.search_active_query.is_none(),
                    self.settings.reduce_motion,
                ) {
                    if self.desktop.home.search_active_query.is_some() {
                        clear_search = true;
                    }
                    if cat != category {
                        switch_category = Some(cat);
                    }
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let loading = self.desktop.home.loading.contains(&category);
                if icon_button(
                    ui,
                    &p,
                    Icon::Refresh,
                    tr("Kataloğu yenile", "Refresh catalog"),
                )
                .clicked()
                    && !loading
                {
                    refresh_now = true;
                }
                ui.add_space(6.);
                if m3_button(
                    ui,
                    &p,
                    ButtonKind::Tonal,
                    tr("Daha fazla", "More"),
                    Some(Icon::ArrowRight),
                    true,
                )
                .on_hover_text(tr(
                    "Tüm kataloğu aç",
                    "Browse full infinite catalog",
                ))
                .clicked()
                {
                    open_more = Some((category, BrowseSort::Popularity));
                }
                ui.add_space(10.);
                let sw = (ui.available_width() - 12.).clamp(170., 300.);
                ui.allocate_ui_with_layout(
                    vec2(sw, 40.),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        let resp = ui_theme::search_field(
                            ui,
                            &p,
                            &mut self.desktop.home.search_query,
                            tr("Ara  ·  Ctrl+F", "Search comics  ·  Ctrl+F"),
                            sw,
                        );
                        if focus_search {
                            resp.request_focus();
                        }
                        if (resp.has_focus() || resp.lost_focus())
                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        {
                            submit_search = true;
                        }
                        if self.desktop.home.search_query.is_empty()
                            && self.desktop.home.search_active_query.is_some()
                        {
                            clear_search = true;
                        }
                    },
                );
            });
        });
        ui.add_space(6.);
        divider(&mut ui, &p);
        ui.add_space(10.);

        if clear_search {
            self.desktop.home.search_query.clear();
            self.desktop.home.search_active_query = None;
            self.desktop.home.search_results.clear();
            self.desktop.home.search_loading = false;
            self.desktop.home.search_error = None;
        }
        if submit_search {
            self.trigger_home_search(ctx);
        }
        if let Some(cat) = switch_category {
            self.desktop.home.category = cat;
            self.ensure_home_catalog(ctx, cat, false);
        }
        if refresh_now {
            if self.desktop.home.search_active_query.is_some() {
                self.trigger_home_search(ctx);
            } else {
                self.ensure_home_catalog(ctx, self.desktop.home.category, true);
            }
        }

        if let Some(active_q) = self.desktop.home.search_active_query.clone() {
            let s_loading = self.desktop.home.search_loading;
            let s_err = self.desktop.home.search_error.clone();
            let s_items = self.desktop.home.search_results.clone();
            let mut clear_clicked = false;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{}: '{}'",
                        tr("Arama sonuçları", "Search results"),
                        active_q
                    ))
                    .font(font_bold(17.))
                    .color(p.on_surface),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if m3_button(
                        ui,
                        &p,
                        ButtonKind::Text,
                        tr("Aramayı temizle", "Clear search"),
                        Some(Icon::Close),
                        true,
                    )
                    .clicked()
                    {
                        clear_clicked = true;
                    }
                });
            });
            ui.add_space(8.);
            ScrollArea::vertical()
                .id_salt("home_search_results_scroll")
                .auto_shrink([false, false])
                .show(&mut ui, |ui| {
                    if s_loading && s_items.is_empty() {
                        ui.add_space(48.);
                        ui.vertical_centered(|ui| {
                            ui.spinner();
                            ui.add_space(10.);
                            text(
                                ui,
                                tr("Aranıyor…", "Searching…"),
                                15.,
                                p.on_surface_variant,
                            );
                        });
                    } else if let Some(err) = s_err {
                        ui.add_space(36.);
                        ui.vertical_centered(|ui| {
                            text(ui, &err, 14., p.error);
                        });
                    } else if s_items.is_empty() {
                        ui.add_space(48.);
                        ui.vertical_centered(|ui| {
                            text(
                                ui,
                                tr("Sonuç bulunamadı.", "No matching comics found."),
                                15.,
                                p.on_surface_variant,
                            );
                        });
                    } else {
                        let avail_w = (ui.available_width() - 10.).max(320.);
                        let card_w = 152.0_f32;
                        let cover_h = 216.0_f32;
                        let card_h = cover_h + 44.0_f32;
                        let gap = 16.0_f32;
                        let cols = ((avail_w + gap) / (card_w + gap)).floor().max(2.0) as usize;
                        let grid_w = cols as f32 * card_w + (cols.saturating_sub(1)) as f32 * gap;
                        let left_pad = ((avail_w - grid_w) * 0.5).max(0.0);
                        let row_h = card_h + gap;
                        for (row_idx, row_items) in s_items.chunks(cols).enumerate() {
                            let (row_rect, _) =
                                ui.allocate_exact_size(vec2(avail_w, row_h), Sense::hover());
                            if !ui.is_rect_visible(row_rect) {
                                continue;
                            }
                            for (col_idx, item) in row_items.iter().enumerate() {
                                let x = row_rect.left() + left_pad + col_idx as f32 * (card_w + gap);
                                let card_rect =
                                    Rect::from_min_size(egui::pos2(x, row_rect.top()), vec2(card_w, card_h));
                                let cover = self.url_cover(ctx, &item.cover_url);
                                let resp = ui.interact(
                                    card_rect,
                                    ui.id().with(("home_search_card", row_idx, col_idx)),
                                    Sense::click(),
                                );
                                let hovered = resp.hovered();
                                let cover_rect = Rect::from_min_size(card_rect.min, vec2(card_w, cover_h));
                                ui_theme::paint_cover(ui, &p, cover_rect, cover.as_ref(), &item.title, 10.);
                                if hovered {
                                    ui.painter().rect_stroke(
                                        cover_rect,
                                        10.,
                                        egui::Stroke::new(2., p.primary),
                                    );
                                }
                                if let Some(sc) = item.score {
                                    let badge = Rect::from_min_size(
                                        cover_rect.min + vec2(6., 6.),
                                        vec2(38., 20.),
                                    );
                                    ui.painter().rect_filled(badge, 6., Color32::from_black_alpha(180));
                                    ui.painter().text(
                                        badge.center(),
                                        Align2::CENTER_CENTER,
                                        format!("{sc}%"),
                                        font_bold(11.),
                                        Color32::WHITE,
                                    );
                                }
                                let title_rect = Rect::from_min_size(
                                    egui::pos2(card_rect.left(), cover_rect.bottom() + 6.),
                                    vec2(card_w, 34.),
                                );
                                let font = font_medium(13.);
                                let short = ui_theme::ellipsize(ctx, &item.title, &font, card_w * 1.9);
                                ui.painter().text(
                                    title_rect.min,
                                    Align2::LEFT_TOP,
                                    short,
                                    font,
                                    p.on_surface,
                                );
                                if resp.clicked() {
                                    clicked_item = Some(item.clone());
                                }
                            }
                        }
                    }
                });
            if clear_clicked {
                self.desktop.home.search_query.clear();
                self.desktop.home.search_active_query = None;
                self.desktop.home.search_results.clear();
                self.desktop.home.search_loading = false;
                self.desktop.home.search_error = None;
            }
            if let Some(item) = clicked_item {
                self.open_home_source_picker(ctx, item);
            }
            self.home_source_picker_modal(ctx, &p);
            return;
        }

        let active_cat = self.desktop.home.category;
        let is_loading = self.desktop.home.loading.contains(&active_cat);
        let err_msg = self.desktop.home.errors.get(&active_cat).cloned();
        let catalog = self.desktop.home.catalogs.get(&active_cat).cloned();

        ScrollArea::vertical()
            .id_salt(("home_catalog_scroll", active_cat))
            .auto_shrink([false, false])
            .show(&mut ui, |ui| {
                if let Some(cat_data) = catalog {
                    let shelves = [
                        (
                            tr("Popüler", "Famous"),
                            &cat_data.famous,
                            "famous",
                            BrowseSort::Popularity,
                        ),
                        (
                            tr("Devam Edenler", "Ongoing"),
                            &cat_data.ongoing,
                            "ongoing",
                            BrowseSort::Ongoing,
                        ),
                        (
                            tr("Trendler", "Trending"),
                            &cat_data.trending,
                            "trending",
                            BrowseSort::Trending,
                        ),
                        (
                            tr("Yeni", "New"),
                            &cat_data.newest,
                            "new",
                            BrowseSort::Newest,
                        ),
                    ];
                    for (heading, items, shelf_id, sort) in shelves {
                        if items.is_empty() {
                            continue;
                        }
                        let (item, want_more) =
                            self.home_shelf(ui, ctx, &p, heading, items, (active_cat, shelf_id));
                        if let Some(it) = item {
                            clicked_item = Some(it);
                        }
                        if want_more {
                            open_more = Some((active_cat, sort));
                        }
                        ui.add_space(22.);
                    }
                    ui.add_space(76.); // Breathing room above floating Currently Reading button
                } else if is_loading {
                    ui.add_space(64.);
                    ui.vertical_centered(|ui| {
                        ui.spinner();
                        ui.add_space(10.);
                        text(
                            ui,
                            &crate::trf!(
                                "{} kataloğu yükleniyor…",
                                "Loading {} catalog…",
                                active_cat.label()
                            ),
                            15.,
                            p.on_surface_variant,
                        );
                    });
                } else if let Some(err) = err_msg {
                    ui.add_space(48.);
                    ui.vertical_centered(|ui| {
                        text(
                            ui,
                            tr("Katalog yüklenemedi", "Could not load catalog"),
                            17.,
                            p.on_surface,
                        );
                        ui.add_space(6.);
                        text(ui, &err, 13.5, p.on_surface_variant);
                        ui.add_space(14.);
                        if m3_button(
                            ui,
                            &p,
                            ButtonKind::Tonal,
                            tr("Tekrar dene", "Retry"),
                            Some(Icon::Refresh),
                            true,
                        )
                        .clicked()
                        {
                            self.ensure_home_catalog(ctx, active_cat, true);
                        }
                    });
                }
            });

        if let Some((cat, sort)) = open_more {
            self.desktop.home.category = cat;
            self.desktop.home.full_catalog = Some((cat, sort));
            if !self.desktop.home.full_pages.contains_key(&(cat, sort)) {
                self.fetch_next_full_page(ctx, cat, sort, false);
            }
        }
        if let Some(item) = clicked_item {
            self.open_home_source_picker(ctx, item);
        }

        // Render "Select source" modal if open
        self.home_source_picker_modal(ctx, &p);
    }

    fn home_full_catalog_screen(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        p: &Palette,
        mut category: HomeCategory,
        mut sort: BrowseSort,
    ) {
        let mut go_back = false;
        let mut refresh_now = false;
        let mut clicked_item: Option<HomeItem> = None;

        let rect = ui.available_rect_before_wrap();
        let pad_x = ((rect.width() - 1260.) / 2.).max(24.);
        let content_rect = Rect::from_min_max(
            egui::pos2(rect.left() + pad_x, rect.top() + 18.),
            egui::pos2(rect.right() - pad_x, rect.bottom()),
        );
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(content_rect));

        // Top header: Back + Catalog title + Manga/Manhwa/Manhua tabs + Sort dropdown + Refresh
        ui.horizontal(|ui| {
            if icon_button(ui, p, Icon::Back, tr("Ana Sayfaya dön", "Back to Home")).clicked() {
                go_back = true;
            }
            ui.add_space(6.);
            ui.label(
                RichText::new(crate::trf!(
                    "{} Kataloğu",
                    "{} Catalog",
                    category.label()
                ))
                .font(font_bold(24.))
                .color(p.on_surface),
            );
            ui.add_space(18.);
            for cat in HomeCategory::ALL {
                if tab(
                    ui,
                    p,
                    cat.label(),
                    cat == category,
                    self.settings.reduce_motion,
                ) && cat != category
                {
                    category = cat;
                    self.desktop.home.category = cat;
                    self.desktop.home.full_catalog = Some((category, sort));
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let is_loading = self
                    .desktop
                    .home
                    .full_pages
                    .get(&(category, sort))
                    .is_some_and(|st| st.loading);
                if icon_button(
                    ui,
                    p,
                    Icon::Refresh,
                    tr("Kataloğu yenile", "Refresh catalog"),
                )
                .clicked()
                    && !is_loading
                {
                    refresh_now = true;
                }
                ui.add_space(8.);
                let mut picked_sort = sort;
                egui::ComboBox::from_id_salt("home_full_catalog_sort")
                    .selected_text(
                        RichText::new(picked_sort.label())
                            .font(font_medium(13.5))
                            .color(p.on_surface),
                    )
                    .width(168.)
                    .show_ui(ui, |ui| {
                        for opt in BrowseSort::ALL {
                            ui.selectable_value(&mut picked_sort, opt, opt.label());
                        }
                    });
                if picked_sort != sort {
                    sort = picked_sort;
                    self.desktop.home.full_catalog = Some((category, sort));
                }
                ui.add_space(4.);
                text(ui, tr("Sırala", "Sort"), 13., p.on_surface_variant);
            });
        });

        ui.add_space(6.);
        divider(&mut ui, p);
        ui.add_space(12.);

        if go_back {
            self.desktop.home.full_catalog = None;
            return;
        }
        if refresh_now {
            self.fetch_next_full_page(ctx, category, sort, true);
        } else if !self.desktop.home.full_pages.contains_key(&(category, sort)) {
            self.fetch_next_full_page(ctx, category, sort, false);
        }

        let snapshot = self
            .desktop
            .home
            .full_pages
            .get(&(category, sort))
            .map(|st| (st.items.clone(), st.loading, st.has_next, st.error.clone()))
            .unwrap_or_else(|| (Vec::new(), false, true, None));
        let (items, is_loading, has_next, err_msg) = snapshot;

        let mut want_next_page = false;
        let mut retry_page = false;

        let out = ScrollArea::vertical()
            .id_salt(("home_full_catalog_scroll", category, sort))
            .auto_shrink([false, false])
            .show(&mut ui, |ui| {
                let avail_w = (ui.available_width() - 10.).max(320.);
                let card_w = 152.0_f32;
                let cover_h = 216.0_f32;
                let card_h = cover_h + 44.0_f32;
                let gap = 16.0_f32;
                let cols = ((avail_w + gap) / (card_w + gap)).floor().max(2.0) as usize;
                let grid_w = cols as f32 * card_w + (cols.saturating_sub(1)) as f32 * gap;
                let left_pad = ((avail_w - grid_w) * 0.5).max(0.0);

                if items.is_empty() && is_loading {
                    ui.add_space(64.);
                    ui.vertical_centered(|ui| {
                        ui.spinner();
                        ui.add_space(10.);
                        text(
                            ui,
                            &crate::trf!(
                                "{} kataloğu yükleniyor…",
                                "Loading {} catalog…",
                                category.label()
                            ),
                            15.,
                            p.on_surface_variant,
                        );
                    });
                } else if items.is_empty() {
                    if let Some(err) = err_msg.as_deref() {
                        ui.add_space(48.);
                        ui.vertical_centered(|ui| {
                            text(
                                ui,
                                tr("Katalog yüklenemedi", "Could not load catalog"),
                                17.,
                                p.on_surface,
                            );
                            ui.add_space(6.);
                            text(ui, err, 13.5, p.on_surface_variant);
                            ui.add_space(14.);
                            if m3_button(
                                ui,
                                p,
                                ButtonKind::Tonal,
                                tr("Tekrar dene", "Retry"),
                                Some(Icon::Refresh),
                                true,
                            )
                            .clicked()
                            {
                                retry_page = true;
                            }
                        });
                    }
                } else {
                    let row_h = card_h + gap;
                    for (row_idx, row_items) in items.chunks(cols).enumerate() {
                        let (row_rect, _) =
                            ui.allocate_exact_size(vec2(avail_w, row_h), Sense::hover());
                        if !ui.is_rect_visible(row_rect) {
                            continue;
                        }
                        for (col_idx, item) in row_items.iter().enumerate() {
                            let x = row_rect.left() + left_pad + col_idx as f32 * (card_w + gap);
                            let card_rect = Rect::from_min_size(
                                egui::pos2(x, row_rect.top()),
                                vec2(card_w, card_h),
                            );
                            if self.paint_catalog_card(
                                ui,
                                ctx,
                                p,
                                card_rect,
                                cover_h,
                                item,
                                ("full_card", category, sort, row_idx, col_idx),
                            ) {
                                clicked_item = Some(item.clone());
                            }
                        }
                    }

                    ui.add_space(12.);
                    ui.vertical_centered(|ui| {
                        if is_loading {
                            ui.spinner();
                            ui.add_space(6.);
                            text(
                                ui,
                                tr("Daha fazla yükleniyor…", "Loading more…"),
                                13.5,
                                p.on_surface_variant,
                            );
                        } else if let Some(err) = err_msg.as_deref() {
                            text(ui, err, 13., p.error);
                            ui.add_space(8.);
                            if m3_button(
                                ui,
                                p,
                                ButtonKind::Tonal,
                                tr("Daha fazla yükle", "Retry loading more"),
                                Some(Icon::Refresh),
                                true,
                            )
                            .clicked()
                            {
                                retry_page = true;
                            }
                        } else if !has_next {
                            text(
                                ui,
                                tr("Listenin sonu", "End of catalog"),
                                13.,
                                p.on_surface_variant,
                            );
                        }
                    });
                    ui.add_space(80.);
                }
            });

        // Auto-load next page when scrolled within ~680px of the bottom
        let remaining = out.content_size.y - (out.state.offset.y + out.inner_rect.height());
        if has_next && !is_loading && err_msg.is_none() && (items.is_empty() || remaining < 680.0) {
            want_next_page = true;
        }

        if retry_page || want_next_page {
            self.fetch_next_full_page(ctx, category, sort, false);
        }
        if let Some(item) = clicked_item {
            self.open_home_source_picker(ctx, item);
        }
    }

    fn home_shelf(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        p: &Palette,
        heading: &str,
        items: &[HomeItem],
        salt: (HomeCategory, &str),
    ) -> (Option<HomeItem>, bool) {
        let mut clicked: Option<HomeItem> = None;
        let mut want_more = false;
        let scroll_id = ui.id().with(("home_shelf", salt));
        let mut scroll_delta: f32 = 0.0;

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(heading)
                    .font(font_bold(19.))
                    .color(p.on_surface),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, p, Icon::ArrowRight, tr("Sağa kaydır", "Scroll right"))
                    .clicked()
                {
                    scroll_delta = 520.0;
                }
                if icon_button(ui, p, Icon::Back, tr("Sola kaydır", "Scroll left")).clicked() {
                    scroll_delta = -520.0;
                }
                ui.add_space(6.);
                let (mr, mresp) = ui.allocate_exact_size(vec2(66., 28.), Sense::click());
                if mresp.hovered() {
                    ui.painter()
                        .rect_filled(mr, 14., Palette::alpha(p.primary, 28));
                }
                ui.painter().text(
                    mr.center(),
                    Align2::CENTER_CENTER,
                    tr("Tümü ›", "More ›"),
                    font_medium(13.),
                    p.primary,
                );
                if mresp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    want_more = true;
                }
            });
        });
        ui.add_space(8.);

        let mut sa = ScrollArea::horizontal()
            .id_salt(scroll_id)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded);
        if scroll_delta != 0.0 {
            let current_x = ui
                .ctx()
                .memory(|m| m.data.get_temp::<f32>(scroll_id.with("offset_x")))
                .unwrap_or(0.0);
            sa = sa.horizontal_scroll_offset((current_x + scroll_delta).max(0.0));
        }

        let out = sa.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.;
                let card_w = 148.;
                let cover_h = 210.;
                let card_h = cover_h + 44.;
                for (idx, item) in items.iter().enumerate() {
                    let (rect, _) =
                        ui.allocate_exact_size(vec2(card_w, card_h), Sense::hover());
                    if self.paint_catalog_card(
                        ui,
                        ctx,
                        p,
                        rect,
                        cover_h,
                        item,
                        ("shelf_card", salt, idx),
                    ) {
                        clicked = Some(item.clone());
                    }
                }
            });
        });

        ui.ctx()
            .memory_mut(|m| m.data.insert_temp(scroll_id.with("offset_x"), out.state.offset.x));
        (clicked, want_more)
    }

    fn home_source_picker_modal(&mut self, ctx: &Context, p: &Palette) {
        let Some(picker_snapshot) = self.desktop.home.picker.as_ref().map(|pk| {
            (
                pk.opened_frame,
                pk.item.clone(),
                pk.sources.clone(),
                pk.show_all,
                pk.pinned_indices.clone(),
            )
        }) else {
            return;
        };
        let (opened_frame, item, all_sources, show_all, pinned_indices) = picker_snapshot;
        let mut sources: Vec<(usize, String, Option<String>, SourceAvailability)> = if show_all {
            all_sources
        } else {
            all_sources
                .into_iter()
                .filter(|(idx, _, _, _)| pinned_indices.contains(idx))
                .collect()
        };
        let can_backdrop_close = ctx.cumulative_pass_nr() > opened_frame;
        let screen = ctx.screen_rect();
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut open_choice: Option<(usize, SearchResult)> = None;
        let mut go_extensions = false;
        let mut trigger_show_all = false;
        let mut trigger_pinned_only = false;

        // Sort: Available first (pinned before unpinned), then Checking, then NotFound, then Error
        sources.sort_by_key(|(idx, name, _, avail)| {
            let rank = match avail {
                SourceAvailability::Available(_) => 0u8,
                SourceAvailability::Checking => 1u8,
                SourceAvailability::NotFound => 2u8,
                SourceAvailability::Error(_) => 3u8,
            };
            let pin_rank = if pinned_indices.contains(idx) { 0u8 } else { 1u8 };
            (rank, pin_rank, name.to_lowercase())
        });

        let cover = self.url_cover(ctx, &item.cover_url);
        let source_icons: Vec<Option<egui::TextureHandle>> = sources
            .iter()
            .map(|(_, _, pkg, _)| {
                pkg.as_deref()
                    .and_then(|pkg| self.extension_icon_texture(ctx, pkg, None))
            })
            .collect();

        egui::Area::new("home_source_picker_backdrop".into())
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(r, 0., Color32::from_black_alpha(164));
                if can_backdrop_close && resp.clicked() {
                    close = true;
                }
            });

        egui::Area::new("home_source_picker_dialog".into())
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, vec2(0., 0.))
            .show(ctx, |ui| {
                let modal_w = (screen.width() * 0.44).clamp(420., 560.);
                egui::Frame::none()
                    .fill(p.surface_container)
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        Palette::alpha(p.outline_variant, 190),
                    ))
                    .inner_margin(22.)
                    .rounding(16.)
                    .show(ui, |ui| {
                        ui.set_width(modal_w);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr("Kaynak seç", "Select source"))
                                    .font(font_bold(20.))
                                    .color(p.on_surface),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                close |= icon_button(ui, p, Icon::Close, tr("Kapat", "Close"))
                                    .clicked();
                            });
                        });
                        ui.add_space(12.);

                        // Selected comic preview strip
                        ui.horizontal(|ui| {
                            let thumb_sz = vec2(48., 68.);
                            let (tr_rect, _) = ui.allocate_exact_size(thumb_sz, Sense::hover());
                            ui_theme::paint_cover(ui, p, tr_rect, cover.as_ref(), &item.title, 7.);
                            ui.add_space(10.);
                            ui.vertical(|ui| {
                                ui.add_space(4.);
                                ui.label(
                                    RichText::new(&item.title)
                                        .font(font_bold(15.5))
                                        .color(p.on_surface),
                                );
                                let sub = if let Some(s) = item.score.filter(|&s| s > 0) {
                                    format!(
                                        "{}  ·  ★ {:.1}",
                                        item.category.label(),
                                        s as f32 / 10.0
                                    )
                                } else {
                                    item.category.label().to_string()
                                };
                                text(ui, &sub, 13., p.on_surface_variant);
                            });
                        });

                        ui.add_space(12.);
                        divider(ui, p);
                        ui.add_space(8.);

                        // Pinned vs Show all sources bar
                        ui.horizontal(|ui| {
                            let scope_label = if show_all {
                                format!(
                                    "{} ({})",
                                    tr("Tüm kaynaklar", "All sources"),
                                    sources.len()
                                )
                            } else {
                                format!(
                                    "{} ({})",
                                    tr("Sabitlenmiş kaynaklar", "Pinned sources"),
                                    sources.len()
                                )
                            };
                            text(ui, &scope_label, 12.5, p.on_surface_variant);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if !show_all {
                                    if m3_button(
                                        ui,
                                        p,
                                        ButtonKind::Tonal,
                                        tr("Tüm kaynakları göster", "Show all sources"),
                                        None,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        trigger_show_all = true;
                                    }
                                } else if !pinned_indices.is_empty() {
                                    if m3_button(
                                        ui,
                                        p,
                                        ButtonKind::Tonal,
                                        tr("Yalnızca sabitli", "Pinned only"),
                                        None,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        trigger_pinned_only = true;
                                    }
                                }
                            });
                        });
                        ui.add_space(8.);

                        if sources.is_empty() {
                            ui.vertical_centered(|ui| {
                                ui.add_space(12.);
                                let empty_msg = if !show_all {
                                    tr(
                                        "Sabitlenmiş kaynak yok. Tüm kaynakları gösterebilir veya kaynak sabitleyebilirsiniz.",
                                        "No pinned sources yet. Click 'Show all sources' or pin your favorite sources.",
                                    )
                                } else {
                                    tr(
                                        "Kullanılabilir kaynak yok.",
                                        "No sources available for the active engine.",
                                    )
                                };
                                text(ui, empty_msg, 13.5, p.on_surface_variant);
                                ui.add_space(12.);
                                ui.horizontal(|ui| {
                                    if !show_all
                                        && m3_button(
                                            ui,
                                            p,
                                            ButtonKind::Filled,
                                            tr("Tüm kaynakları göster", "Show all sources"),
                                            None,
                                            true,
                                        )
                                        .clicked()
                                    {
                                        trigger_show_all = true;
                                    }
                                    let goto_label = if self.settings.manga_backend == settings::MangaBackend::Kotatsu {
                                        tr("Kotatsu Kaynaklarına git", "Go to Kotatsu Sources")
                                    } else {
                                        tr("Tachiyomi Uzantılarına git", "Go to Tachiyomi Extensions")
                                    };
                                    if m3_button(
                                        ui,
                                        p,
                                        if show_all { ButtonKind::Filled } else { ButtonKind::Tonal },
                                        goto_label,
                                        Some(Icon::Extension),
                                        true,
                                    )
                                    .clicked()
                                    {
                                        go_extensions = true;
                                        close = true;
                                    }
                                });
                                ui.add_space(8.);
                            });
                        } else {
                            let list_h = (screen.height() - 250.).clamp(260., 560.);
                            let desired_h = ((sources.len() as f32) * 58.0 + 12.0).min(list_h);
                            ScrollArea::vertical()
                                .max_height(list_h)
                                .min_scrolled_height(desired_h)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 6.;
                                    for (idx, (source_idx, source_name, _, avail)) in
                                        sources.iter().enumerate()
                                    {
                                        let is_avail =
                                            matches!(avail, SourceAvailability::Available(_));
                                        let (r, resp) = ui.allocate_exact_size(
                                            vec2(ui.available_width(), 52.),
                                            if is_avail {
                                                Sense::click()
                                            } else {
                                                Sense::hover()
                                            },
                                        );
                                        let bg = if is_avail && resp.hovered() {
                                            p.surface_highest
                                        } else if is_avail {
                                            p.surface_high
                                        } else {
                                            Palette::alpha(p.surface, 130)
                                        };
                                        ui.painter().rect_filled(r, 10., bg);
                                        if is_avail {
                                            ui.painter().rect_stroke(
                                                r.shrink(0.5),
                                                10.,
                                                egui::Stroke::new(
                                                    1.0_f32,
                                                    if resp.hovered() {
                                                        p.primary
                                                    } else {
                                                        Palette::alpha(p.outline_variant, 150)
                                                    },
                                                ),
                                            );
                                        }

                                        let icon_rect = Rect::from_center_size(
                                            r.left_center() + vec2(24., 0.),
                                            vec2(26., 26.),
                                        );
                                        if let Some(tex) = source_icons[idx].as_ref() {
                                            ui_theme::paint_extension_icon(
                                                ui,
                                                p,
                                                icon_rect,
                                                Some(tex),
                                                6.,
                                            );
                                        } else {
                                            paint_icon(
                                                ui.painter(),
                                                icon_rect,
                                                Icon::Cloud,
                                                if is_avail {
                                                    p.primary
                                                } else {
                                                    p.on_surface_variant
                                                },
                                                1.8,
                                            );
                                        }

                                        let text_x = r.left() + 48.;
                                        let right_edge = r.right() - 14.;
                                        let status_x = right_edge - 92.;
                                        let max_w = (status_x - text_x - 8.).max(60.);

                                        match avail {
                                            SourceAvailability::Available(sr) => {
                                                let name_shown = ui_theme::ellipsize(
                                                    ui.ctx(),
                                                    source_name,
                                                    &font_medium(14.5),
                                                    max_w,
                                                );
                                                ui.painter().text(
                                                    egui::pos2(text_x, r.top() + 17.),
                                                    Align2::LEFT_CENTER,
                                                    name_shown,
                                                    font_medium(14.5),
                                                    p.on_surface,
                                                );
                                                let match_shown = ui_theme::ellipsize(
                                                    ui.ctx(),
                                                    &sr.title,
                                                    &font_regular(12.5),
                                                    max_w,
                                                );
                                                ui.painter().text(
                                                    egui::pos2(text_x, r.top() + 36.),
                                                    Align2::LEFT_CENTER,
                                                    match_shown,
                                                    font_regular(12.5),
                                                    p.on_surface_variant,
                                                );
                                                ui.painter().text(
                                                    egui::pos2(right_edge - 18., r.center().y),
                                                    Align2::RIGHT_CENTER,
                                                    tr("Mevcut", "Available"),
                                                    font_medium(12.5),
                                                    p.primary,
                                                );
                                                paint_icon(
                                                    ui.painter(),
                                                    Rect::from_center_size(
                                                        egui::pos2(right_edge - 6., r.center().y),
                                                        vec2(14., 14.),
                                                    ),
                                                    Icon::ChevronRight,
                                                    p.primary,
                                                    1.8,
                                                );
                                                if resp
                                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                    .clicked()
                                                {
                                                    open_choice = Some((*source_idx, sr.clone()));
                                                    close = true;
                                                }
                                            }
                                            SourceAvailability::Checking => {
                                                ui.painter().text(
                                                    egui::pos2(text_x, r.center().y),
                                                    Align2::LEFT_CENTER,
                                                    source_name,
                                                    font_regular(14.),
                                                    p.on_surface,
                                                );
                                                ui.painter().text(
                                                    egui::pos2(right_edge, r.center().y),
                                                    Align2::RIGHT_CENTER,
                                                    tr("Kontrol ediliyor…", "Checking…"),
                                                    font_regular(12.5),
                                                    p.on_surface_variant,
                                                );
                                                ctx.request_repaint_after(
                                                    std::time::Duration::from_millis(120),
                                                );
                                            }
                                            SourceAvailability::NotFound => {
                                                ui.painter().text(
                                                    egui::pos2(text_x, r.center().y),
                                                    Align2::LEFT_CENTER,
                                                    source_name,
                                                    font_regular(14.),
                                                    Palette::alpha(p.on_surface_variant, 175),
                                                );
                                                ui.painter().text(
                                                    egui::pos2(right_edge, r.center().y),
                                                    Align2::RIGHT_CENTER,
                                                    tr("Bulunamadı", "Not available"),
                                                    font_regular(12.5),
                                                    Palette::alpha(p.on_surface_variant, 150),
                                                );
                                            }
                                            SourceAvailability::Error(err) => {
                                                ui.painter().text(
                                                    egui::pos2(text_x, r.center().y),
                                                    Align2::LEFT_CENTER,
                                                    source_name,
                                                    font_regular(14.),
                                                    Palette::alpha(p.on_surface_variant, 175),
                                                );
                                                ui.painter().text(
                                                    egui::pos2(right_edge, r.center().y),
                                                    Align2::RIGHT_CENTER,
                                                    tr("Hata", "Unavailable"),
                                                    font_regular(12.5),
                                                    Palette::alpha(p.error, 190),
                                                );
                                                resp.on_hover_text(err);
                                            }
                                        }
                                    }
                                });
                        }
                    });
            });

        if trigger_show_all {
            self.expand_home_source_picker_all(ctx);
        } else if trigger_pinned_only {
            if let Some(pk) = &mut self.desktop.home.picker {
                pk.show_all = false;
            }
        }
        if close {
            self.desktop.home.picker_gen += 1;
            self.desktop
                .home
                .active_picker_gen
                .store(self.desktop.home.picker_gen, std::sync::atomic::Ordering::Relaxed);
            self.desktop.home.picker = None;
        }
        if go_extensions {
            let target_page = if self.settings.manga_backend == settings::MangaBackend::Kotatsu {
                MorePage::KotatsuSources
            } else {
                MorePage::Extensions
            };
            self.navigate(ctx, Tab::More, target_page, None);
        }
        if let Some((source_idx, result)) = open_choice {
            self.open_from_global(ctx, source_idx, &result);
        }
    }

    /// Floating "Currently reading" button shown in desktop mode outside the reader.
    /// Hovering reveals a cross (`×`) button to dismiss it; clicking resumes the exact chapter & page.
    pub(in crate::gui) fn currently_reading_overlay(&mut self, ctx: &Context) {
        if self.reader_open || self.desktop.home.picker.is_some() {
            return;
        }
        let Some(((manga_name, chapter_name), entry)) = self
            .progress
            .entries
            .iter()
            .filter(|(_, e)| e.total > 0)
            .max_by_key(|(_, e)| e.at)
            .map(|((m, c), e)| ((m.clone(), c.clone()), *e))
        else {
            return;
        };
        if self.desktop.home.currently_reading_dismissed_at == Some(entry.at) {
            return;
        }

        let p = self.pal();
        let cover = self
            .mangas
            .iter()
            .position(|m| m.name == manga_name)
            .and_then(|idx| self.cover_texture(ctx, idx))
            .or_else(|| {
                self.history_meta
                    .get(&manga_name)
                    .map(|meta| meta.thumbnail.clone())
                    .filter(|url| !url.is_empty())
                    .and_then(|url| self.url_cover(ctx, &url))
            });

        let mut open_now = false;
        let mut dismiss_now = false;
        let card_w = 316.0_f32;
        let card_h = 74.0_f32;

        egui::Area::new("currently_reading_pill".into())
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, vec2(-22., -20.))
            .show(ctx, |ui| {
                let (outer, _) =
                    ui.allocate_exact_size(vec2(card_w + 10., card_h + 10.), Sense::hover());
                let card_rect = Rect::from_min_size(
                    egui::pos2(outer.left(), outer.bottom() - card_h),
                    vec2(card_w, card_h),
                );
                let close_center = egui::pos2(card_rect.right() - 4., card_rect.top() + 4.);
                let close_rect = Rect::from_center_size(close_center, vec2(24., 24.));

                let pointer_pos = ctx.input(|i| i.pointer.hover_pos());
                let hovering_zone = pointer_pos.is_some_and(|pos| {
                    card_rect.expand(4.).contains(pos) || close_rect.contains(pos)
                });

                let card_resp = ui.interact(
                    card_rect,
                    ui.id().with("currently_reading_btn"),
                    Sense::click(),
                );
                let close_resp = if hovering_zone {
                    Some(ui.interact(
                        close_rect,
                        ui.id().with("currently_reading_close"),
                        Sense::click(),
                    ))
                } else {
                    None
                };

                let bg = if card_resp.hovered() {
                    p.surface_highest
                } else {
                    p.surface_container
                };
                ui.painter().rect_filled(
                    card_rect.translate(vec2(0., 3.)),
                    14.,
                    Color32::from_black_alpha(95),
                );
                ui.painter().rect_filled(card_rect, 14., bg);
                ui.painter().rect_stroke(
                    card_rect.shrink(0.5),
                    14.,
                    egui::Stroke::new(
                        1.0_f32,
                        if card_resp.hovered() {
                            p.primary
                        } else {
                            Palette::alpha(p.outline_variant, 200)
                        },
                    ),
                );

                let thumb = Rect::from_min_size(card_rect.min + vec2(10., 9.), vec2(40., 56.));
                ui_theme::paint_cover(ui, &p, thumb, cover.as_ref(), &manga_name, 7.);

                let page_label = format!("{} / {}", entry.page + 1, entry.total.max(1));
                let pill_w = (page_label.len() as f32 * 7.2 + 18.).clamp(52., 84.);
                let pill_rect = Rect::from_center_size(
                    egui::pos2(card_rect.right() - 12. - pill_w / 2., card_rect.center().y),
                    vec2(pill_w, 26.),
                );
                ui.painter()
                    .rect_filled(pill_rect, 13., Palette::alpha(p.primary, 36));
                ui.painter().rect_stroke(
                    pill_rect.shrink(0.5),
                    13.,
                    egui::Stroke::new(1.0_f32, Palette::alpha(p.primary, 110)),
                );
                ui.painter().text(
                    pill_rect.center(),
                    Align2::CENTER_CENTER,
                    page_label,
                    font_medium(12.),
                    p.primary,
                );

                let tx = thumb.right() + 11.;
                let max_text_w = (pill_rect.left() - tx - 10.).max(40.);
                ui.painter().text(
                    egui::pos2(tx, card_rect.top() + 15.),
                    Align2::LEFT_CENTER,
                    tr("ŞU AN OKUNUYOR", "CURRENTLY READING"),
                    font_bold(10.),
                    p.primary,
                );
                let title_shown =
                    ui_theme::ellipsize(ctx, &manga_name, &font_bold(14.), max_text_w);
                ui.painter().text(
                    egui::pos2(tx, card_rect.top() + 35.),
                    Align2::LEFT_CENTER,
                    title_shown,
                    font_bold(14.),
                    p.on_surface,
                );
                let chap_shown =
                    ui_theme::ellipsize(ctx, &chapter_name, &font_regular(12.5), max_text_w);
                ui.painter().text(
                    egui::pos2(tx, card_rect.top() + 55.),
                    Align2::LEFT_CENTER,
                    chap_shown,
                    font_regular(12.5),
                    p.on_surface_variant,
                );

                if let Some(cr) = close_resp {
                    let c_bg = if cr.hovered() {
                        p.error
                    } else {
                        p.surface_highest
                    };
                    let c_fg = if cr.hovered() {
                        Color32::WHITE
                    } else {
                        p.on_surface
                    };
                    ui.painter().circle_filled(close_center, 11., c_bg);
                    ui.painter().circle_stroke(
                        close_center,
                        11.,
                        egui::Stroke::new(1.0_f32, Palette::alpha(p.outline_variant, 200)),
                    );
                    paint_icon(
                        ui.painter(),
                        Rect::from_center_size(close_center, vec2(12., 12.)),
                        Icon::Close,
                        c_fg,
                        2.0,
                    );
                    if cr
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(tr("Kapat", "Dismiss"))
                        .clicked()
                    {
                        dismiss_now = true;
                    }
                }

                if !dismiss_now
                    && card_resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                {
                    open_now = true;
                }
            });

        if dismiss_now {
            self.desktop.home.currently_reading_dismissed_at = Some(entry.at);
        } else if open_now {
            self.resume_history_entry(ctx, &manga_name, &chapter_name, entry.page);
        }
    }
}
