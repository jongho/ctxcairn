//! Reads the body of one commit. Not called when opening the graph — only for visible rows and the selected commit.

use gix::ObjectId;

use crate::Result;

#[derive(Debug, Clone, Default)]
pub struct Person {
    pub name: String,
    pub email: String,
    /// Unix seconds.
    pub time: i64,
    /// Offset from UTC in seconds. Used to show the time in the author's own time zone.
    pub offset: i32,
}

#[derive(Debug, Clone, Default)]
pub struct CommitDetail {
    pub id: String,
    pub message: String,
    pub author: Person,
    pub committer: Person,
    pub parents: Vec<String>,
}

/// Subject and author name used for one graph row.
pub fn summary(repo: &gix::Repository, id: ObjectId) -> Result<(String, String)> {
    let commit = repo.find_object(id)?.try_into_commit()?;
    let subject = commit.message()?.summary().to_string();
    let author = commit.author()?.name.to_string();
    Ok((subject, author))
}

pub fn detail(repo: &gix::Repository, id: ObjectId) -> Result<CommitDetail> {
    let commit = repo.find_object(id)?.try_into_commit()?;
    let person = |s: gix::actor::SignatureRef<'_>| {
        let time = s.time().unwrap_or_default();
        Person { name: s.name.to_string(), email: s.email.to_string(), time: time.seconds, offset: time.offset }
    };
    Ok(CommitDetail {
        id: id.to_string(),
        message: commit.message_raw()?.to_string(),
        author: person(commit.author()?),
        committer: person(commit.committer()?),
        parents: commit.parent_ids().map(|p| p.to_string()).collect(),
    })
}
