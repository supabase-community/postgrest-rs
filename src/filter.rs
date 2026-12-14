use std::borrow::Cow;

use crate::Builder;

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

/// Appends one value of a PostgREST list, such as `in.(a,b)`, to `out`. A
/// value with a reserved character, or an empty value, goes in double
/// quotes, with `"` and `\` escaped by a backslash.
fn push_list_value(out: &mut String, value: &str) {
    let needs_quotes = value.is_empty()
        || value.contains(|c: char| matches!(c, ',' | '(' | ')' | '"' | '\\') || c.is_whitespace());
    if needs_quotes {
        push_quoted(out, value);
    } else {
        out.push_str(value);
    }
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

impl Builder {
    /// Filters on `column` with any PostgREST `operator`, such as
    /// `isdistinct` or `imatch`: sends `column=operator.value`. `value` is
    /// sent as it is, and PostgREST checks the operator, so an operator
    /// without its own method here still works. The operator methods, such
    /// as [`eq`](Builder::eq), are shorthands for this one.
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
        V: AsRef<str>,
    {
        self.queries.push((
            column.as_ref().into(),
            format!("{}.{}", operator.as_ref(), value.as_ref()),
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
        V: AsRef<str>,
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
    ///     .not("name", "eq", "New Zealand")
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn not<T, U, V>(self, column: T, operator: U, value: V) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
        V: AsRef<str>,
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
    ///     .and("name.eq.New Zealand,or(id.gte.1,capital.is.null)")
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn and<T>(mut self, filters: T) -> Self
    where
        T: AsRef<str>,
    {
        self.queries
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
    ///     .or("name.eq.New Zealand,or(id.gte.1,capital.is.null)")
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn or<T>(mut self, filters: T) -> Self
    where
        T: AsRef<str>,
    {
        self.queries
            .push(("or".to_string(), format!("({})", filters.as_ref())));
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
    ///     .eq("name", "New Zealand")
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn eq<T, U>(self, column: T, filter: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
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
    ///     .neq("name", "China")
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn neq<T, U>(self, column: T, filter: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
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
    ///     .gt("id", "20")
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn gt<T, U>(self, column: T, filter: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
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
    ///     .gte("id", "20")
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn gte<T, U>(self, column: T, filter: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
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
    ///     .lt("id", "20")
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn lt<T, U>(self, column: T, filter: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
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
    ///     .lte("id", "20")
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn lte<T, U>(self, column: T, filter: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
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
    ///     .like("name", "%United%")
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    ///
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("countries")
    ///     .like("name", "%United States%")
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn like<T, U>(self, column: T, pattern: U) -> Self
    where
        T: AsRef<str>,
        U: Into<String>,
    {
        let pattern = pattern.into().replace('%', "*");
        self.filter(column, "like", pattern)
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
    ///     .ilike("name", "%United%")
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    ///
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("countries")
    ///     .ilike("name", "%united states%")
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn ilike<T, U>(self, column: T, pattern: U) -> Self
    where
        T: AsRef<str>,
        U: Into<String>,
    {
        let pattern = pattern.into().replace('%', "*");
        self.filter(column, "ilike", pattern)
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
    ///     .is("name", "null")
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn is<T, U>(self, column: T, filter: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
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
    ///     .in_("name", vec!["China", "France"])
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    ///
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("countries")
    ///     .in_("capitals", vec!["Beijing,China", "Paris,France"])
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    ///
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("recipes")
    ///     .in_("food_supplies", vec!["carrot (big)", "carrot (small)"])
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn in_<T, U, V>(mut self, column: T, values: U) -> Self
    where
        T: AsRef<str>,
        U: IntoIterator<Item = V>,
        V: AsRef<str>,
    {
        let mut list = String::from("in.(");
        for (i, value) in values.into_iter().enumerate() {
            if i > 0 {
                list.push(',');
            }
            push_list_value(&mut list, value.as_ref());
        }
        list.push(')');
        self.queries.push((column.as_ref().into(), list));
        self
    }

    /// Finds the rows whose array, range or `jsonb` value in `column`
    /// contains every element of `value` (`cs`): for example `{a,b}`,
    /// `[1,5)` or `{"a":1}`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client.from("users").contains("age_range", "[26,27)");
    /// ```
    pub fn contains<T, U>(self, column: T, value: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.filter(column, "cs", value)
    }

    /// Finds the rows where every element of the array, range or `jsonb`
    /// value in `column` is in `value` (`cd`): the column value is a subset
    /// of `value`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client.from("users").contained_by("age_range", "[0,10)");
    /// ```
    pub fn contained_by<T, U>(self, column: T, value: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.filter(column, "cd", value)
    }

    /// Finds the rows whose array or range value in `column` shares at least
    /// one element with `value` (`ov`).
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client.from("users").overlaps("age_range", "[29,30)");
    /// ```
    pub fn overlaps<T, U>(self, column: T, value: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.filter(column, "ov", value)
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
    /// let query = client.from("users").range_lt("age_range", "[20,25)");
    /// ```
    pub fn range_lt<T, U>(self, column: T, range: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.filter(column, "sl", range)
    }

    /// Finds the rows whose range in `column` is strictly right of `range`
    /// (`sr`). See [`Builder::range_lt`] for `range`.
    pub fn range_gt<T, U>(self, column: T, range: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.filter(column, "sr", range)
    }

    /// Finds the rows whose range in `column` does not extend to the left of
    /// `range` (`nxl`). See [`Builder::range_lt`] for `range`.
    pub fn range_gte<T, U>(self, column: T, range: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.filter(column, "nxl", range)
    }

    /// Finds the rows whose range in `column` does not extend to the right of
    /// `range` (`nxr`). See [`Builder::range_lt`] for `range`.
    pub fn range_lte<T, U>(self, column: T, range: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.filter(column, "nxr", range)
    }

    /// Finds the rows whose range in `column` touches `range` with no gap
    /// and no overlap (`adj`). See [`Builder::range_lt`] for `range`.
    pub fn range_adjacent<T, U>(self, column: T, range: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.filter(column, "adj", range)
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
    /// let query = client.from("users").text_search(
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
        self.filter(column, options.filter_operator(), query)
    }
}
