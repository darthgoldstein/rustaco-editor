/// One entry of TypeScript's `Diagnostics` table.
#[derive(Clone, Copy, Debug)]
pub struct Message {
    pub code: u32,
    pub category: u32,
    pub text: &'static str,
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub code: u32,
    pub category: u32,
    pub start: u32,
    pub length: u32,
    /// The message with its arguments filled in.
    pub message: Vec<u16>,
    pub related: Vec<Diagnostic>,
}

/// `formatStringFromArgs`.
pub fn format_message(text: &str, args: &[&[u16]]) -> Vec<u16> {
    let mut out = Vec::with_capacity(text.len());
    let mut units = text.encode_utf16().peekable();
    while let Some(unit) = units.next() {
        if unit == u16::from(b'{') {
            let mut probe = units.clone();
            let mut index = 0usize;
            let mut digits = 0;
            while let Some(&next) = probe.peek() {
                if !(u16::from(b'0')..=u16::from(b'9')).contains(&next) {
                    break;
                }
                index = index * 10 + usize::from(next - u16::from(b'0'));
                digits += 1;
                probe.next();
            }
            if digits > 0 && probe.peek() == Some(&u16::from(b'}')) && index < args.len() {
                probe.next();
                units = probe;
                out.extend_from_slice(args[index]);
                continue;
            }
        }
        out.push(unit);
    }
    out
}

impl Diagnostic {
    pub fn new(start: u32, length: u32, message: Message, args: &[&[u16]]) -> Self {
        Diagnostic {
            code: message.code,
            category: message.category,
            start,
            length,
            message: format_message(message.text, args),
            related: Vec::new(),
        }
    }
}
