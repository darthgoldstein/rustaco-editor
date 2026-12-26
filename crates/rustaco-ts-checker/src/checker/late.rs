//! Late binding: members whose names are computed from `unique symbol` or literal types.

use super::data::*;
use super::Checker;

impl<'p> Checker<'p> {
    pub(crate) fn get_late_bound_symbol(&mut self, symbol: SymbolId) -> SymbolId {
        if symbol == 0 || self.symbol(symbol).flags & crate::generated::flags::symbol_flags::CLASS_MEMBER == 0 {
            return symbol;
        }
        if self.symbol(symbol).name != self.names.computed {
            return symbol;
        }
        self.unported("lateBindMember")
    }

    pub(crate) fn get_resolved_members_or_exports_of_symbol(&mut self, symbol: SymbolId, exports: bool) -> TableId {
        let cached = if exports { self.links(symbol).resolved_exports } else { self.links(symbol).resolved_members };
        if cached != 0 {
            return cached;
        }
        let early = if exports { self.symbol(symbol).exports } else { self.symbol(symbol).members };
        let early = if early != 0 { early } else { self.empty_symbols };
        let computed = self.symbol(symbol).declarations.clone().into_iter().any(|d| {
            self.members_of(d).iter().any(|&m| {
                let name = self.name(m);
                name.is_some() && self.kind(name) == rustaco_ts_syntax::kind::COMPUTED_PROPERTY_NAME
            })
        });
        if computed {
            self.unported("late-bound members");
        }
        if exports {
            self.links_mut(symbol).resolved_exports = early;
        } else {
            self.links_mut(symbol).resolved_members = early;
        }
        early
    }
}
