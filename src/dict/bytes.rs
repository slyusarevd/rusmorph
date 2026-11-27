use std::ops::Range;

pub(crate) fn check_size(bytes: &[u8]) -> Result<(), super::Error> {
    if bytes.len() > super::MAX_DICTIONARY_BYTES {
        return Err(super::Error::InvalidFormat("словарь больше 64 МиБ".into()));
    }
    Ok(())
}

// Последовательно читает поля в пределах заданного участка файла.
pub(crate) struct FieldReader<'a> {
    data: &'a [u8],
    next: usize,
    end: usize,
}

impl<'a> FieldReader<'a> {
    pub(crate) fn new(data: &'a [u8], range: Range<usize>) -> FieldReader<'a> {
        FieldReader {
            data,
            next: range.start,
            end: range.end,
        }
    }

    pub(crate) fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }

    pub(crate) fn u64(&mut self) -> Option<u64> {
        self.take().map(u64::from_le_bytes)
    }

    // Первое u64 задает смещение от начала файла, второе - длину секции в байтах.
    pub(crate) fn section_range(
        &mut self,
        truncated: &'static str,
    ) -> Result<Range<usize>, &'static str> {
        let start = usize::try_from(self.u64().ok_or(truncated)?)
            .map_err(|_| "смещение секции не помещается в usize")?;
        let len = usize::try_from(self.u64().ok_or(truncated)?)
            .map_err(|_| "длина секции не помещается в usize")?;
        let end = start.checked_add(len).ok_or("переполнение границ секции")?;
        if end > self.data.len() {
            return Err("секция выходит за границы файла");
        }
        Ok(start..end)
    }

    pub(crate) fn fields<const N: usize>(&mut self, count: usize) -> Option<Range<usize>> {
        let len = count.checked_mul(N)?;
        let end = self.next.checked_add(len)?;
        if end > self.end {
            return None;
        }
        let range = self.next..end;
        self.next = end;
        Some(range)
    }

    pub(crate) fn rest(&self) -> Range<usize> {
        self.next..self.end
    }

    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let range = self.fields::<N>(1)?;
        self.data.get(range)?.first_chunk().copied()
    }
}
