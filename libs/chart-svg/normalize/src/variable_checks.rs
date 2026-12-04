//! The compile gate on variable declarations (Python's `validate_variable_value`,
//! `validate_choice_type` and `validate_presets_scope`, run for every board of the tree): each
//! declaration, hidden or shown, is judged by [`crate::values::check_declaration`].

use crate::compile::CompileError;
use crate::tree::nested;
use board_model::variable::Variable;
use model_core::{At, Build};

type Patch = <board_model::board::Board as model_core::Leaf>::Patch;

pub(crate) fn check(patch: &Patch) -> Result<(), CompileError> {
    for (name, var) in &patch.body.variables {
        let var = Variable::build(var.clone(), &At::ROOT).map_err(|e| CompileError::internal(format!("{e:?}")))?;
        crate::values::check_declaration(name, &var).map_err(|d| CompileError::Invalid(vec![d]))?;
    }
    let below = patch.body.layout.as_ref().map(nested).unwrap_or_default();
    for (name, var) in below.iter().filter_map(|n| n.variables).flatten() {
        let var = Variable::build_authored(var.clone(), &At::ROOT).map_err(|e| CompileError::internal(format!("{e:?}")))?;
        crate::values::check_declaration(name, &var).map_err(|mut d| {
            d.path = None;
            CompileError::Invalid(vec![d])
        })?;
    }
    Ok(())
}
