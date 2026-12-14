use crate::Builder;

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
    /// client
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
    /// client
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

    /// Finds the rows that do not match the filter: sends
    /// `column=not.operator.value`. The arguments are those of
    /// [`filter`](Builder::filter), in the same order.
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

    /// Finds all rows whose json, array, or range value on the stated `column`
    /// contains the values specified in `filter`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("users")
    ///     .cs("age_range", "(10,20)")
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn cs<T, U>(self, column: T, filter: U) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.filter(column, "cs", filter)
    }

    /// Finds all rows whose json, array, or range value on the stated `column`
    /// is contained by the specified `filter`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("users")
    ///     .cd("age_range", "(10,20)")
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn cd<T, U>(self, column: T, filter: U) -> Self
    where
        T: Into<String>,
        U: AsRef<str>,
    {
        self.filter(column.into(), "cd", filter)
    }

    /// Finds all rows whose range value on the stated `column` is strictly to
    /// the left of the specified `range`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("users")
    ///     .sl("age_range", (10, 20))
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn sl<T>(self, column: T, range: (i64, i64)) -> Self
    where
        T: Into<String>,
    {
        self.filter(column.into(), "sl", format!("({},{})", range.0, range.1))
    }

    /// Finds all rows whose range value on the stated `column` is strictly to
    /// the right of the specified `range`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("table")
    ///     .sr("age_range", (10, 20))
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn sr<T>(self, column: T, range: (i64, i64)) -> Self
    where
        T: Into<String>,
    {
        self.filter(column.into(), "sr", format!("({},{})", range.0, range.1))
    }

    /// Finds all rows whose range value on the stated `column` does not extend
    /// to the left of the specified `range`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("table")
    ///     .nxl("age_range", (10, 20))
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn nxl<T>(self, column: T, range: (i64, i64)) -> Self
    where
        T: Into<String>,
    {
        self.filter(column.into(), "nxl", format!("({},{})", range.0, range.1))
    }

    /// Finds all rows whose range value on the stated `column` does not extend
    /// to the right of the specified `range`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("table")
    ///     .nxr("age_range", (10, 20))
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn nxr<T>(self, column: T, range: (i64, i64)) -> Self
    where
        T: Into<String>,
    {
        self.filter(column.into(), "nxr", format!("({},{})", range.0, range.1))
    }

    /// Finds all rows whose range value on the stated `column` is adjacent to
    /// the specified `range`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("table")
    ///     .adj("age_range", (10, 20))
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn adj<T>(self, column: T, range: (i64, i64)) -> Self
    where
        T: Into<String>,
    {
        self.filter(column.into(), "adj", format!("({},{})", range.0, range.1))
    }

    /// Finds all rows whose array or range value on the stated `column`
    /// overlaps with the specified `filter`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("table")
    ///     .ov("age_range", "(10,20)")
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn ov<T, U>(self, column: T, filter: U) -> Self
    where
        T: Into<String>,
        U: AsRef<str>,
    {
        self.filter(column.into(), "ov", filter)
    }

    /// Finds all rows whose tsvector value on the stated `column` matches
    /// to_tsquery(`tsquery`).
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("table")
    ///     .fts("phrase", "The Fat Cats", Some("english"))
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn fts<T, U>(self, column: T, tsquery: U, config: Option<&str>) -> Self
    where
        T: Into<String>,
        U: AsRef<str>,
    {
        let config = if let Some(conf) = config {
            format!("({})", conf)
        } else {
            String::new()
        };
        self.filter(column.into(), format!("fts{}", config), tsquery)
    }

    /// Finds all rows whose tsvector value on the stated `column` matches
    /// plainto_tsquery(`tsquery`).
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("table")
    ///     .plfts("phrase", "The Fat Cats", None)
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn plfts<T, U>(self, column: T, tsquery: U, config: Option<&str>) -> Self
    where
        T: Into<String>,
        U: AsRef<str>,
    {
        let config = if let Some(conf) = config {
            format!("({})", conf)
        } else {
            String::new()
        };
        self.filter(column.into(), format!("plfts{}", config), tsquery)
    }

    /// Finds all rows whose tsvector value on the stated `column` matches
    /// phraseto_tsquery(`tsquery`).
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("table")
    ///     .phfts("phrase", "The Fat Cats", Some("english"))
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn phfts<T, U>(self, column: T, tsquery: U, config: Option<&str>) -> Self
    where
        T: Into<String>,
        U: AsRef<str>,
    {
        let config = if let Some(conf) = config {
            format!("({})", conf)
        } else {
            String::new()
        };
        self.filter(column.into(), format!("phfts{}", config), tsquery)
    }

    /// Finds all rows whose tsvector value on the stated `column` matches
    /// websearch_to_tsquery(`tsquery`).
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let rows: Vec<serde_json::Value> = Postgrest::new("http://localhost:3000")
    ///     .from("table")
    ///     .wfts("phrase", "The Fat Cats", None)
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn wfts<T, U>(self, column: T, tsquery: U, config: Option<&str>) -> Self
    where
        T: Into<String>,
        U: AsRef<str>,
    {
        let config = if let Some(conf) = config {
            format!("({})", conf)
        } else {
            String::new()
        };
        self.filter(column.into(), format!("wfts{}", config), tsquery)
    }
}
