//! Optional serde support, enabled with the `serde` feature.

use serde::{Serialize, de::DeserializeOwned};

use crate::{Builder, Postgrest, PostgrestError};

impl Builder {
    /// Performs an INSERT of a serializable `body` into the table.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    /// use serde::Serialize;
    ///
    /// #[derive(Serialize)]
    /// struct User<'a> {
    ///     username: &'a str,
    ///     status: &'a str,
    /// }
    ///
    /// # fn run() -> Result<(), serde_json::Error> {
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// client
    ///     .from("users")
    ///     .insert_json(&[User { username: "soedirgo", status: "online" }])?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn insert_json<T>(self, body: &T) -> Result<Self, serde_json::Error>
    where
        T: Serialize + ?Sized,
    {
        Ok(self.insert(serde_json::to_string(body)?))
    }

    /// Performs an upsert of a serializable `body` into the table.
    /// See [`Builder::upsert`].
    pub fn upsert_json<T>(self, body: &T) -> Result<Self, serde_json::Error>
    where
        T: Serialize + ?Sized,
    {
        Ok(self.upsert(serde_json::to_string(body)?))
    }

    /// Performs an UPDATE using a serializable `body` on the table.
    /// See [`Builder::update`].
    pub fn update_json<T>(self, body: &T) -> Result<Self, serde_json::Error>
    where
        T: Serialize + ?Sized,
    {
        Ok(self.update(serde_json::to_string(body)?))
    }

    /// Executes the request and deserializes the JSON response body into `T`.
    ///
    /// Like [`Builder::execute`], this returns [`PostgrestError::Api`] if
    /// PostgREST returns a non-success status code.
    ///
    /// Use `Vec<T>` for normal requests, and `T` with [`Builder::single`].
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    /// use serde::Deserialize;
    ///
    /// #[derive(Deserialize)]
    /// struct User {
    ///     username: String,
    /// }
    ///
    /// # async fn run() -> Result<(), postgrest::PostgrestError> {
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let users: Vec<User> = client
    ///     .from("users")
    ///     .select("username")
    ///     .execute_json()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn execute_json<T>(self) -> Result<T, PostgrestError>
    where
        T: DeserializeOwned,
    {
        let bytes = self.execute().await?.bytes().await?;
        Ok(serde_json::from_slice(&bytes)?)
    }
}

impl Postgrest {
    /// Performs a stored procedure call with serializable `params`.
    /// See [`Postgrest::rpc`].
    pub fn rpc_json<T, U>(&self, function: T, params: &U) -> Result<Builder, serde_json::Error>
    where
        T: AsRef<str>,
        U: Serialize + ?Sized,
    {
        Ok(self.rpc(function, serde_json::to_string(params)?))
    }
}
