use super::reply::Reply;
use std::collections::VecDeque;
use std::io::{self, IoSlice};
use tokio::io::{AsyncWrite, AsyncWriteExt};

// A pipeline of 16 bulk replies can send its headers, payloads, and terminators in one write.
const MAX_IO_SLICES: usize = 48;
const MAX_WRITE_BYTES: usize = 256 * 1024;

/// Queues ordered replies and tracks progress through partial socket writes.
#[derive(Default)]
pub(super) struct ReplyWriter {
    /// Reply owners are released as their last bytes are written.
    pending: VecDeque<Reply>,

    /// Bytes already written from the first reply.
    offset: usize,

    /// Remaining wire bytes across the queue.
    bytes: usize,
}

impl ReplyWriter {
    /// Enqueues the next reply in connection order.
    pub(super) fn push(&mut self, reply: Reply) {
        self.bytes += reply.wire_len();
        self.pending.push_back(reply);
    }

    /// Returns whether there is any pending output.
    pub(super) fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// Returns the number of live reply owners queued for writing.
    pub(super) fn len(&self) -> usize {
        self.pending.len()
    }

    /// Returns the wire bytes still queued for writing.
    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }

    /// Sends pending replies, preserving the write cursor if this future is dropped.
    pub(super) async fn flush(&mut self, output: &mut (impl AsyncWrite + Unpin)) -> io::Result<()> {
        while !self.is_empty() {
            let mut slices = [IoSlice::new(&[]); MAX_IO_SLICES];
            let count = self.fill_slices(&mut slices);
            let written = output.write_vectored(&slices[..count]).await?;
            if written == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }

            self.advance(written);
        }

        Ok(())
    }

    /// Borrows a bounded run of wire slices starting at the current cursor.
    fn fill_slices<'a>(&'a self, slices: &mut [IoSlice<'a>]) -> usize {
        let mut count = 0;
        let mut budget = MAX_WRITE_BYTES;
        let mut skip = self.offset;

        for reply in &self.pending {
            for part in reply.parts() {
                if skip >= part.len() {
                    skip -= part.len();
                    continue;
                }

                let take = (part.len() - skip).min(budget);
                slices[count] = IoSlice::new(&part[skip..skip + take]);
                skip = 0;
                count += 1;
                budget -= take;

                if count == slices.len() || budget == 0 {
                    return count;
                }
            }
        }

        count
    }

    /// Accounts for a successful write and drops each fully transmitted reply.
    fn advance(&mut self, mut written: usize) {
        self.bytes -= written;
        while let Some(reply) = self.pending.front() {
            let remaining = reply.wire_len() - self.offset;
            if written < remaining {
                self.offset += written;
                break;
            }

            written -= remaining;

            self.offset = 0;
            self.pending.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;
    use futures_util::FutureExt;
    use neru_store::{Store, StoreConfig};
    use tokio::io::{AsyncReadExt, duplex};

    #[tokio::test]
    async fn short_writes_resume_at_the_cursor_and_release_each_lease() -> color_eyre::Result<()> {
        let store = Store::start_configured(StoreConfig::default())?;
        let key = Bytes::from_static(b"k");
        store
            .set(key.clone(), Bytes::from_static(b"a\x00\xff"))
            .await?;

        let (mut output, mut reader) = duplex(5);
        let mut replies = ReplyWriter::default();
        replies.push(Reply::value(store.get(key.clone()).await?));
        replies.push(Reply::integer(42));

        assert!(replies.flush(&mut output).now_or_never().is_none());
        store.set(key, Bytes::from_static(b"new")).await?;
        assert_eq!(store.stats().await?[0].charged_bytes, 7);

        let mut first = [0; 5];
        reader.read_exact(&mut first).await?;
        assert_eq!(&first, b"$3\r\na");
        assert!(replies.flush(&mut output).now_or_never().is_none());
        assert_eq!(replies.len(), 1);
        assert_eq!(store.stats().await?[0].charged_bytes, 4);

        let mut middle = [0; 5];
        reader.read_exact(&mut middle).await?;
        assert_eq!(&middle, b"\x00\xff\r\n:");
        replies.flush(&mut output).await?;
        assert!(replies.is_empty());

        let mut end = [0; 4];
        reader.read_exact(&mut end).await?;
        assert_eq!(&end, b"42\r\n");
        Ok(())
    }

    #[tokio::test]
    async fn dropping_replies_after_a_write_failure_releases_the_lease() -> color_eyre::Result<()> {
        let store = Store::start_configured(StoreConfig::default())?;
        let key = Bytes::from_static(b"k");
        store.set(key.clone(), Bytes::from_static(b"abc")).await?;
        let mut replies = ReplyWriter::default();
        replies.push(Reply::value(store.get(key.clone()).await?));
        assert!(store.del(key).await?);
        assert_eq!(store.stats().await?[0].charged_bytes, 3);

        let (mut output, reader) = duplex(2);
        assert!(replies.flush(&mut output).now_or_never().is_none());
        drop(reader);
        assert_eq!(
            replies.flush(&mut output).await.unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
        drop(replies);
        assert_eq!(store.stats().await?[0].charged_bytes, 0);
        Ok(())
    }
}
