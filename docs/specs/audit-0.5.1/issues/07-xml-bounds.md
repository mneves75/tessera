# XML readers: attribute and namespace bounds everywhere

Status: open
Type: security fix
Owner: executor

`crates/npp_core/src/formats/xml.rs` already prescans with `MAX_DEPTH`,
`MAX_ELEMENT_ATTRIBUTES` and a total attribute cap before parsing. Three readers bypass it:
`crates/npp_core/src/udl.rs` `read` (UDL files reach roxmltree directly; one file in
`userDefineLangs` can stall every launch), and the quick-xml readers in
`crates/npp_core/src/function_list.rs` and `crates/npp_core/src/project.rs` (every attribute goes
through quick-xml's duplicate check with no per-element cap). A cancelled Function List parse
also keeps running.

Decision: route all three through the same prescan (or the same limits, if a reader cannot use
it) before parsing, refusing the file with the error those readers already return for malformed
XML. Give the Function List parse a cancellation check between elements if its caller already
has a cancel flag; if not, report that in the ticket instead of adding one. Tests: a UDL, a
functionList rule and a .workspace file with too many attributes on one element are refused
quickly.
