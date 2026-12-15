use std::{
    borrow::Cow,
    fmt::{Display, Write},
    rc::Rc,
    sync::Arc,
};

use crate::{
    Builder,
    builder::param_key,
    phase::{Filterable, Format},
};

/// Options for [`Builder::text_search`]: the function that parses the query,
/// and the text search configuration.
///
/// The default parses the query with `to_tsquery` and uses the default
/// configuration of the database.
///
/// ```
/// use postgrest::TextSearchOptions;
///
/// let options = TextSearchOptions::default().websearch().config("english");
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[must_use]
pub struct TextSearchOptions {
    /// The PostgREST operator of the parser, such as `wfts`.
    operator: &'static str,
    config: Option<String>,
}

impl Default for TextSearchOptions {
    fn default() -> Self {
        TextSearchOptions {
            operator: "fts",
            config: None,
        }
    }
}

impl TextSearchOptions {
    /// Parses the query with `plainto_tsquery`: the words must all match.
    pub fn plain(mut self) -> Self {
        self.operator = "plfts";
        self
    }

    /// Parses the query with `phraseto_tsquery`: the words must match in
    /// order.
    pub fn phrase(mut self) -> Self {
        self.operator = "phfts";
        self
    }

    /// Parses the query with `websearch_to_tsquery`, as a web search engine
    /// does: `"quoted phrases"`, `or` and `-word`.
    pub fn websearch(mut self) -> Self {
        self.operator = "wfts";
        self
    }

    /// The text search configuration, such as `english`.
    pub fn config(mut self, config: impl Into<String>) -> Self {
        self.config = Some(config.into());
        self
    }

    /// The PostgREST operator, with the configuration: `wfts(english)`.
    fn filter_operator(&self) -> Cow<'static, str> {
        match &self.config {
            Some(config) => format!("{}({config})", self.operator).into(),
            None => self.operator.into(),
        }
    }
}

/// Whether `value` must go in double quotes in a PostgREST list: it is empty,
/// or it has a reserved character or whitespace.
fn needs_quotes(value: &str) -> bool {
    value.is_empty()
        || value.contains(|c: char| matches!(c, ',' | '(' | ')' | '"' | '\\') || c.is_whitespace())
}

/// Appends one value of a PostgREST list, such as `in.(a,b)`, to `out`, in
/// double quotes when [`needs_quotes`] says so.
fn push_list_value(out: &mut String, value: &str) {
    if needs_quotes(value) {
        push_quoted(out, value);
    } else {
        out.push_str(value);
    }
}

/// Appends one element of a PostgreSQL array literal, such as `{a,b}`, to
/// `out`. Besides the list rules, `{`, `}` and an unquoted `NULL` have a
/// meaning there, so they go in quotes too.
fn push_array_value(out: &mut String, value: &str) {
    if needs_quotes(value) || value.contains(['{', '}']) || value.eq_ignore_ascii_case("null") {
        push_quoted(out, value);
    } else {
        out.push_str(value);
    }
}

/// `prefix`, then `values` separated by commas, each written by `push`, then
/// `close`: for example `in.(a,b)`.
fn join_values<I, V>(prefix: &str, values: I, close: char, push: fn(&mut String, &str)) -> String
where
    I: IntoIterator<Item = V>,
    V: Display,
{
    let mut out = String::from(prefix);
    let mut text = String::new();
    for (i, value) in values.into_iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        text.clear();
        write!(text, "{value}").expect("writing to a String does not fail");
        push(&mut out, &text);
    }
    out.push(close);
    out
}

/// A pattern of [`Builder::like`] and its kin: PostgREST reads `*` as the
/// SQL `%`, which a URL would otherwise have to escape.
fn like_pattern(pattern: &str) -> String {
    pattern.replace('%', "*")
}

/// Appends `value` to `out` in double quotes, with `"` and `\\` escaped by a
/// backslash.
pub(crate) fn push_quoted(out: &mut String, value: &str) {
    out.push('"');
    for c in value.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
}

/// The value of [`Builder::contains`], [`Builder::contained_by`] and
/// [`Builder::overlaps`]: a raw literal, or the elements of an array.
///
/// - A string (`&str`, `String`, `Cow<str>`, `Box<str>`, `Arc<str>` or
///   `Rc<str>`) is sent as it is: an array literal such as `{a,b}`, a range
///   such as `[1,5)`, or `jsonb` such as `{"a":1}`.
/// - A list (`Vec<T>`, `[T; N]`, `&[T]`, `&Vec<T>` or `&[T; N]`, where `T`
///   is [`Display`]) is sent as an array literal. Each element is quoted
///   when it needs it, so `["a,b"]` is one element, not two. To pass an
///   iterator, collect it into a `Vec` first.
///
/// This trait is sealed: it is implemented only for the types above.
///
/// ```
/// use postgrest::Postgrest;
///
/// let client = Postgrest::new("https://your.postgrest.endpoint");
/// let tag = "work, home";
/// let query = client
///     .from("notes")
///     .select("*")
///     .contains("tags", [tag])
///     .overlaps("during", "[2024-01-01,2024-02-01)");
/// ```
pub trait FilterLiteral: sealed::Sealed {}

mod sealed {
    pub trait Sealed {
        /// The text that the filter sends.
        fn into_literal(self) -> String;
    }
}

macro_rules! raw_literal {
    ($($ty:ty),*) => {$(
        impl FilterLiteral for $ty {}
        impl sealed::Sealed for $ty {
            fn into_literal(self) -> String {
                AsRef::<str>::as_ref(&self).to_owned()
            }
        }
    )*};
}

raw_literal!(
    &str,
    String,
    &String,
    Cow<'_, str>,
    Box<str>,
    Arc<str>,
    Rc<str>
);

macro_rules! array_literal {
    ($([$($generics:tt)*] $ty:ty),* $(,)?) => {$(
        impl<$($generics)*> FilterLiteral for $ty {}
        impl<$($generics)*> sealed::Sealed for $ty {
            fn into_literal(self) -> String {
                join_values("{", self, '}', push_array_value)
            }
        }
    )*};
}

array_literal!(
    [T: Display] Vec<T>,
    [T: Display] &Vec<T>,
    [T: Display] &[T],
    [T: Display, const N: usize] [T; N],
    [T: Display, const N: usize] &[T; N],
);

impl<Op: Filterable, F: Format> Builder<Op, F> {
    /// Filters on `column` with any PostgREST `operator`, such as `eq` or
    /// `isdistinct`: sends `column=operator.value`. `value` is any
    /// [`Display`] type and is sent as its text. PostgREST checks the
    /// operator, so an operator without its own method here still works. The
    /// operator methods, such as [`eq`](Builder::eq), are shorthands for this
    /// one.
    ///
    /// A `serde_json::Value` displays as JSON, so a JSON string is sent in
    /// quotes and matches no row: pass `value.as_str()` instead.
    ///
    /// A `not.` prefix negates the operator, as in `not.in`. Quote a value
    /// with PostgREST's reserved characters (`,` `.` `:` `(` `)`) yourself.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .select("*")
    ///     .filter("status", "isdistinct", "ONLINE");
    /// ```
    pub fn filter<T, U, V>(mut self, column: T, operator: U, value: V) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
        V: Display,
    {
        self.core.queries.push((
            column.as_ref().into(),
            format!("{}.{value}", operator.as_ref()),
        ));
        self
    }

    /// Finds the rows where each column of `pairs` equals its value: an
    /// [`eq`](Builder::eq) filter for each pair.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .select("*")
    ///     .match_([("status", "ONLINE"), ("username", "supabot")]);
    /// ```
    pub fn match_<I, K, V>(self, pairs: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: AsRef<str>,
        V: Display,
    {
        pairs
            .into_iter()
            .fold(self, |builder, (column, value)| builder.eq(column, value))
    }

    /// Negates [`filter(column, operator, value)`](Builder::filter): sends
    /// `column=not.operator.value`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("countries")
    ///     .select("*")
    ///     .not("name", "eq", "New Zealand")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn not<T, U, V>(self, column: T, operator: U, value: V) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
        V: Display,
    {
        self.filter(column, format!("not.{}", operator.as_ref()), value)
    }

    /// Finds all rows satisfying all of the filters.
    ///
    /// # Note
    ///
    /// If your column/filter contains PostgREST's reserved characters, you need
    /// to surround them with double quotes (not percent encoded). See
    /// [here](https://postgrest.org/en/v7.0.0/api.html#reserved-characters) for
    /// details.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("countries")
    ///     .select("*")
    ///     .and("name.eq.New Zealand,or(id.gte.1,capital.is.null)")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn and<T>(mut self, filters: T) -> Self
    where
        T: AsRef<str>,
    {
        self.core
            .queries
            .push(("and".to_string(), format!("({})", filters.as_ref())));
        self
    }

    /// Finds all rows satisfying at least one of the filters.
    ///
    /// # Note
    ///
    /// If your column/filter contains PostgREST's reserved characters, you need
    /// to surround them with double quotes (not percent encoded). See
    /// [here](https://postgrest.org/en/v7.0.0/api.html#reserved-characters) for
    /// details.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("countries")
    ///     .select("*")
    ///     .or("name.eq.New Zealand,or(id.gte.1,capital.is.null)")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn or<T>(self, filters: T) -> Self
    where
        T: AsRef<str>,
    {
        self.referenced_or("", filters)
    }

    /// Keeps the rows of the referenced (embedded) `table` that satisfy at
    /// least one of the filters, like [`Builder::or`] for the main table. The
    /// main rows stay, with fewer embedded rows. An empty `table` means the
    /// main table, as `or` does.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("countries")
    ///     .select("name, cities(name)")
    ///     .referenced_or("cities", "name.eq.Paris,population.gt.1000000");
    /// ```
    pub fn referenced_or<T, U>(mut self, table: T, filters: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        let key = param_key(Some(table.as_ref()), "or").into_owned();
        self.core
            .queries
            .push((key, format!("({})", filters.as_ref())));
        self
    }

    /// Finds all rows whose value on the stated `column` exactly matches the
    /// specified `filter`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("countries")
    ///     .select("*")
    ///     .eq("name", "New Zealand")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn eq<T, U>(self, column: T, filter: U) -> Self
    where
        T: AsRef<str>,
        U: Display,
    {
        self.filter(column, "eq", filter)
    }

    /// Finds all rows whose value on the stated `column` doesn't match the
    /// specified `filter`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("countries")
    ///     .select("*")
    ///     .neq("name", "China")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn neq<T, U>(self, column: T, filter: U) -> Self
    where
        T: AsRef<str>,
        U: Display,
    {
        self.filter(column, "neq", filter)
    }

    /// Finds all rows whose value on the stated `column` is greater than the
    /// specified `filter`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("countries")
    ///     .select("*")
    ///     .gt("id", 20)
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn gt<T, U>(self, column: T, filter: U) -> Self
    where
        T: AsRef<str>,
        U: Display,
    {
        self.filter(column, "gt", filter)
    }

    /// Finds all rows whose value on the stated `column` is greater than or
    /// equal to the specified `filter`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("countries")
    ///     .select("*")
    ///     .gte("id", 20)
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn gte<T, U>(self, column: T, filter: U) -> Self
    where
        T: AsRef<str>,
        U: Display,
    {
        self.filter(column, "gte", filter)
    }

    /// Finds all rows whose value on the stated `column` is less than the
    /// specified `filter`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("countries")
    ///     .select("*")
    ///     .lt("id", 20)
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn lt<T, U>(self, column: T, filter: U) -> Self
    where
        T: AsRef<str>,
        U: Display,
    {
        self.filter(column, "lt", filter)
    }

    /// Finds all rows whose value on the stated `column` is less than or equal
    /// to the specified `filter`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("countries")
    ///     .select("*")
    ///     .lte("id", 20)
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn lte<T, U>(self, column: T, filter: U) -> Self
    where
        T: AsRef<str>,
        U: Display,
    {
        self.filter(column, "lte", filter)
    }

    /// Finds all rows whose value in the stated `column` matches the supplied
    /// `pattern` (case sensitive).
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("countries")
    ///     .select("*")
    ///     .like("name", "%United%")
    ///     .execute()
    ///     .await?;
    ///
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("countries")
    ///     .select("*")
    ///     .like("name", "%United States%")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn like<T, U>(self, column: T, pattern: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.filter(column, "like", like_pattern(pattern.as_ref()))
    }

    /// Finds all rows whose value in the stated `column` matches the supplied
    /// `pattern` (case insensitive).
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("countries")
    ///     .select("*")
    ///     .ilike("name", "%United%")
    ///     .execute()
    ///     .await?;
    ///
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("countries")
    ///     .select("*")
    ///     .ilike("name", "%united states%")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn ilike<T, U>(self, column: T, pattern: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.filter(column, "ilike", like_pattern(pattern.as_ref()))
    }

    /// Finds the rows whose value in `column` matches every pattern of
    /// `patterns` (case sensitive), as [`like`](Builder::like) does for one.
    /// Patterns with a reserved character, such as `,`, go in quotes. With no
    /// patterns, as in SQL, `like_all` keeps every row and
    /// [`like_any`](Builder::like_any) none. Needs PostgREST 11.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client.from("countries").select("*").like_all("name", ["%United%", "%s"]);
    /// ```
    pub fn like_all<T, U, V>(self, column: T, patterns: U) -> Self
    where
        T: AsRef<str>,
        U: IntoIterator<Item = V>,
        V: AsRef<str>,
    {
        self.pattern_quantifier(column, "like(all)", patterns)
    }

    /// Finds the rows whose value in `column` matches at least one pattern
    /// of `patterns` (case sensitive). See [`like_all`](Builder::like_all).
    pub fn like_any<T, U, V>(self, column: T, patterns: U) -> Self
    where
        T: AsRef<str>,
        U: IntoIterator<Item = V>,
        V: AsRef<str>,
    {
        self.pattern_quantifier(column, "like(any)", patterns)
    }

    /// Finds the rows whose value in `column` matches every pattern of
    /// `patterns` (case insensitive). See [`like_all`](Builder::like_all).
    pub fn ilike_all<T, U, V>(self, column: T, patterns: U) -> Self
    where
        T: AsRef<str>,
        U: IntoIterator<Item = V>,
        V: AsRef<str>,
    {
        self.pattern_quantifier(column, "ilike(all)", patterns)
    }

    /// Finds the rows whose value in `column` matches at least one pattern
    /// of `patterns` (case insensitive). See [`like_all`](Builder::like_all).
    pub fn ilike_any<T, U, V>(self, column: T, patterns: U) -> Self
    where
        T: AsRef<str>,
        U: IntoIterator<Item = V>,
        V: AsRef<str>,
    {
        self.pattern_quantifier(column, "ilike(any)", patterns)
    }

    /// Sends `column=operator.{patterns}`, with the patterns in a PostgreSQL
    /// array literal.
    fn pattern_quantifier<T, U, V>(mut self, column: T, operator: &str, patterns: U) -> Self
    where
        T: AsRef<str>,
        U: IntoIterator<Item = V>,
        V: AsRef<str>,
    {
        let patterns = patterns
            .into_iter()
            .map(|pattern| like_pattern(pattern.as_ref()));
        let value = join_values(&format!("{operator}.{{"), patterns, '}', push_array_value);
        self.core.queries.push((column.as_ref().into(), value));
        self
    }

    /// Finds the rows whose value in `column` matches the POSIX regular
    /// expression `pattern` (case sensitive, `match`).
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client.from("countries").select("*").regex("name", "^[A-C]");
    /// ```
    pub fn regex<T, U>(self, column: T, pattern: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.filter(column, "match", pattern.as_ref())
    }

    /// Finds the rows whose value in `column` matches the POSIX regular
    /// expression `pattern`, case insensitive (`imatch`).
    pub fn regex_icase<T, U>(self, column: T, pattern: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.filter(column, "imatch", pattern.as_ref())
    }

    /// Finds the rows whose value in `column` IS DISTINCT FROM `value`: like
    /// [`neq`](Builder::neq), but a row with `null` in `column` is kept too.
    /// `value` is sent as text, so it cannot be SQL `null`: use
    /// [`not("col", "is", "null")`](Builder::not) for that. Needs PostgREST 11.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client.from("users").select("*").is_distinct("status", "ONLINE");
    /// ```
    pub fn is_distinct<T, U>(self, column: T, value: U) -> Self
    where
        T: AsRef<str>,
        U: Display,
    {
        self.filter(column, "isdistinct", value)
    }

    /// A check for exact equality (null, true, false), finds all rows whose
    /// value on the stated `column` exactly match the specified `filter`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("countries")
    ///     .select("*")
    ///     .is("name", "null")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn is<T, U>(self, column: T, filter: U) -> Self
    where
        T: AsRef<str>,
        U: Display,
    {
        self.filter(column, "is", filter)
    }

    /// Finds all rows whose value on the stated `column` is found on the
    /// specified `values`.
    ///
    /// Values that contain `,`, `(`, `)`, `"`, `\` or whitespace, and empty
    /// values, are sent in double quotes, with `"` and `\` escaped.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("countries")
    ///     .select("*")
    ///     .in_("name", vec!["China", "France"])
    ///     .execute()
    ///     .await?;
    ///
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("countries")
    ///     .select("*")
    ///     .in_("capitals", vec!["Beijing,China", "Paris,France"])
    ///     .execute()
    ///     .await?;
    ///
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("recipes")
    ///     .select("*")
    ///     .in_("food_supplies", vec!["carrot (big)", "carrot (small)"])
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn in_<T, U, V>(mut self, column: T, values: U) -> Self
    where
        T: AsRef<str>,
        U: IntoIterator<Item = V>,
        V: Display,
    {
        let list = join_values("in.(", values, ')', push_list_value);
        self.core.queries.push((column.as_ref().into(), list));
        self
    }

    /// Finds the rows whose value in `column` is not in `values`: the
    /// negation of [`in_`](Builder::in_), with the same quoting.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client.from("countries").select("*").not_in("name", ["China", "France"]);
    /// ```
    pub fn not_in<T, U, V>(mut self, column: T, values: U) -> Self
    where
        T: AsRef<str>,
        U: IntoIterator<Item = V>,
        V: Display,
    {
        let list = join_values("not.in.(", values, ')', push_list_value);
        self.core.queries.push((column.as_ref().into(), list));
        self
    }

    /// Finds the rows whose array, range or `jsonb` value in `column`
    /// contains every element of `value` (`cs`). `value` is a list of array
    /// elements, which this method quotes, or a raw literal such as
    /// `[1,5)` or `{"a":1}`: see [`FilterLiteral`].
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client.from("notes").select("*").contains("tags", ["work", "a, b"]);
    /// let query = client.from("users").select("*").contains("age_range", "[26,27)");
    /// ```
    pub fn contains<T, U>(self, column: T, value: U) -> Self
    where
        T: AsRef<str>,
        U: FilterLiteral,
    {
        self.filter(column, "cs", value.into_literal())
    }

    /// Finds the rows where every element of the array, range or `jsonb`
    /// value in `column` is in `value` (`cd`): the column value is a subset
    /// of `value`. `value` is a list of array elements, which this method
    /// quotes, or a raw literal: see [`FilterLiteral`].
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client.from("notes").select("*").contained_by("tags", ["work", "home"]);
    /// let query = client.from("users").select("*").contained_by("age_range", "[0,10)");
    /// ```
    pub fn contained_by<T, U>(self, column: T, value: U) -> Self
    where
        T: AsRef<str>,
        U: FilterLiteral,
    {
        self.filter(column, "cd", value.into_literal())
    }

    /// Finds the rows whose array or range value in `column` shares at least
    /// one element with `value` (`ov`). `value` is a list of array elements,
    /// which this method quotes, or a raw literal: see [`FilterLiteral`].
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client.from("notes").select("*").overlaps("tags", vec!["work", "home"]);
    /// let query = client.from("users").select("*").overlaps("age_range", "[29,30)");
    /// ```
    pub fn overlaps<T, U>(self, column: T, value: U) -> Self
    where
        T: AsRef<str>,
        U: FilterLiteral,
    {
        self.filter(column, "ov", value.into_literal())
    }

    /// Finds the rows whose range in `column` is strictly left of `range`
    /// (`sl`). `range` is a PostgreSQL range literal, with its bounds: for
    /// example `[1,10)`, `(,5]` or `[2024-01-01,2024-02-01)`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client.from("users").select("*").range_lt("age_range", "[20,25)");
    /// ```
    pub fn range_lt<T, U>(self, column: T, range: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.filter(column, "sl", range.as_ref())
    }

    /// Finds the rows whose range in `column` is strictly right of `range`
    /// (`sr`). See [`Builder::range_lt`] for `range`.
    pub fn range_gt<T, U>(self, column: T, range: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.filter(column, "sr", range.as_ref())
    }

    /// Finds the rows whose range in `column` does not extend to the left of
    /// `range` (`nxl`). See [`Builder::range_lt`] for `range`.
    pub fn range_gte<T, U>(self, column: T, range: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.filter(column, "nxl", range.as_ref())
    }

    /// Finds the rows whose range in `column` does not extend to the right of
    /// `range` (`nxr`). See [`Builder::range_lt`] for `range`.
    pub fn range_lte<T, U>(self, column: T, range: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.filter(column, "nxr", range.as_ref())
    }

    /// Finds the rows whose range in `column` touches `range` with no gap
    /// and no overlap (`adj`). See [`Builder::range_lt`] for `range`.
    pub fn range_adjacent<T, U>(self, column: T, range: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.filter(column, "adj", range.as_ref())
    }

    /// Finds the rows whose `tsvector` (or text) value in `column` matches
    /// the full-text search `query`. `options` picks the function that
    /// parses `query` and the text search configuration.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::{Postgrest, TextSearchOptions};
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client.from("users").select("*").text_search(
    ///     "catchphrase",
    ///     "fat -cat",
    ///     TextSearchOptions::default().websearch().config("english"),
    /// );
    /// ```
    pub fn text_search<T, U>(self, column: T, query: U, options: TextSearchOptions) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.filter(column, options.filter_operator(), query.as_ref())
    }
}
