use std::io::{self, BufWriter, Write};

use pitlord_docguard::{Report, format_report_text};

use crate::format::{BUF_CAPACITY, write_json_pretty};

pub fn write_docs_json<W: Write>(writer: W, report: &Report) -> io::Result<()> {
    write_json_pretty(writer, report)
}

pub fn write_docs_text<W: Write>(writer: W, report: &Report) -> io::Result<()> {
    let mut buf = BufWriter::with_capacity(BUF_CAPACITY, writer);
    buf.write_all(format_report_text(report).as_bytes())?;
    buf.flush()
}
