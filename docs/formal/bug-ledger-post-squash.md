# Post-squash regression ledger

This supplement covers the 44 non-merge commits selected by
[`is_fix`](../../tools/bug_ledger.py) in `572deb31..f69c61db`, newest first. The
[archived ledger](bug-ledger.csv) still records the earlier history.

**Property** identifies a randomized check on the named behavior. **Regression** identifies a
fixed example in the current source. **Model** identifies an abstract state-machine check.
**Gap** means this pass found no direct check for the named behavior. A row can identify one
checked part of a multi-part fix and leave other parts open. Existing tests and models are
listed as source evidence. Test execution is a separate question.

The randomized suites used below are
[iOS document properties](../../crates/tessera_ios_core/tests/properties.rs),
[Notes properties](../../crates/notes_core/tests/properties.rs), and
[Notepad++ behavior properties](../../crates/npp_core/tests/bug_ledger_properties.rs).
The iOS fixed examples live in the
[Rust core](../../crates/tessera_ios_core/src/lib.rs) and the
[Swift test target](../../ios/TesseraIOS/TesseraIOSTests/TesseraIOSTests.swift).

| Fix | Evidence |
| --- | --- |
| `f69c61db` | **Property** `regex_ranges_use_lf_bytes_and_utf16_units` checks both coordinates for CRLF and overlapping lookbehind matches. **Regression** `testExportCopyUtf8BomPreservesLeadingFeff` covers recovery export. Alert queue drain and caret handling are separate Swift behaviors. |
| `f03b7c25` | **Regression** `write_bound_checks_reopen_fidelity_on_final_encoded_bytes` and `testNormalizedNoOpCrlfPasteOverExistingBreakDoesNotDesyncUiKit`. |
| `92df5cfe` | **Regression** `write_bound_guards_bomless_utf16_reopen_autodetection`, `testReturnBeforeExistingLineBreakPlacesCaretOnNewBlankLine`, and `testHandleErrorPublishesBackgroundAutosaveFailureToModel`. |
| `c2694445` | **Regression** `testMultiRangeUndoAtExactLineBreakCapValidatesAtomically`. |
| `0e1bb9b1` | **Regression** `write_bound_rejects_line_breaks_past_reopen_limit`, `testNonBreakKeystrokeFastPathMatchesMixedEolExpectations`, and `testSceneURLRelayQueuesMultipleIncomingURLsBeforeControllerAttaches`. |
| `11c1fb63` | **Regression** `decode_rejects_excessive_line_breaks_before_allocating_metadata`, `testDirectoryNotWritablePreservesOriginalAndAllowsSafeExportCopy`, and `testEncodingChangeInvalidatesPriorUndoAndRejectedUndoClearsStack`. |
| `6809209b` | **Property** `simultaneous_range_edits_encode_as_raw_byte_splices`. **Regression** `testWriteBoundReportsDirectoryNotWritableInReadOnlyParentDir` and `testBoundedBackgroundOperationBlocksConcurrentStackingAfterCallerCancellation`. |
| `9b51498e` | **Property** `simultaneous_range_edits_encode_as_raw_byte_splices` checks the Rust edit and EOL output. **Regression** `testMultiRangePasteExceedingSaveLimitIsAtomicAndDropsNoText`, `testReplaceAllAndLineTransformAreUndoableWithoutClearingPriorTypingUndo`, and `testLossyOverwriteConsentCapturedBeforeReloadIsRejectedAfterReload` cover Swift state. |
| `0b0134e1` | **Property** `regex_capture_replacement_preserves_nul_and_untouched_eols` and `simultaneous_range_edits_encode_as_raw_byte_splices`. **Regression** `testDocumentEditingDisabledBlocksMutationsWhileReverting` and `testUtf8RecoveryRejectsExpansionPastSixteenMiBSaveLimit`. |
| `86de7661` | **Property** `trimming_keeps_blank_lines_when_bom_documents_reopen`. **Regression** `line_transforms_preserve_blank_lines_across_cr_lf_adjacency_round_trip` also covers sorting and deduplication. `testBoundedExportFileNameStaysWithinFilesystemComponentLimit` covers export names. |
| `28f94a26` | **Property** `incremental_edit_coalesces_a_cr_lf_pair`. **Regression** `replace_up_to_breaks_cleanly_at_exact_cap_on_stall_cycle` in [search](../../crates/npp_core/src/search/mod.rs). |
| `eeb3c51a` | **Regression** `line_sort_rejects_excessive_line_count_before_allocation`, `regex_replace_all_rejects_expansion_exceeding_save_limit`, and `testRestoreSnapshotRestoresPriorTextAndMixedEolExceptions`. |
| `fefa15f5` | **Property** `incremental_edit_coalesces_a_cr_lf_pair` covers one adjacency case. **Regression** `reconcile_range_edit_handles_return_vs_paste_and_adjacent_mixed_breaks`, `write_bound_rejects_utf16_expansion_past_ios_limit`, and `testStaleSavePayloadAndPreReloadGenerationAreRejectedAfterReload`. |
| `86fb8e5b` | **Property** `incremental_edit_coalesces_a_cr_lf_pair` covers the Rust EOL result. **Regression** `testReloadRefreshesCachedModelAndBlocksStaleOverwrite`, `testNoOpReplaceAllReturnsUnchangedAndClosingRejectsEdits`, and `regex_replace_all_aborts_cleanly_at_output_size_budget`. |
| `4da78568` | **Property** `regex_ranges_use_lf_bytes_and_utf16_units`, `regex_capture_replacement_preserves_nul_and_untouched_eols`, and `trimming_keeps_blank_lines_when_bom_documents_reopen`. **Regression** `testStaleReplaceAllRevisionIsRejected` and `testLossyDecodeRequiresExplicitConfirmAndPreservesOriginalOnCopy`. |
| `49feb5e0` | **Property** `regex_capture_replacement_preserves_nul_and_untouched_eols` checks disjoint replacement EOLs. **Regression** `regex_search_enforces_limit_early` and `write_bound_refuses_lossy_encoding_until_allowed`. |
| `073ca75f` | **Regression** `bound_read_and_write_refuse_external_replacement`, `replace_all_stops_revisiting_zero_width_lookahead`, and `testLossyDecodeRequiresExplicitConfirmAndPreservesOriginalOnCopy`. |
| `18079b96` | **Property** `regex_capture_replacement_preserves_nul_and_untouched_eols`. **Regression** `mixed_eol_and_embedded_nul_survive_ffi_round_trip` exercises the C ABI. |
| `10b9ee5d` | **Regression** `wide_inline_math_scales_to_fit_png_canvas` checks the nested quote rule and wrapped punctuation in [PNG export](../../crates/agentnotes/src/export/png.rs). |
| `1dd2b80a` | **Regression** `wide_inline_math_scales_to_fit_png_canvas` for nested math and `preview_action_toggles_rich_preview_without_duplicating_panes` for two-tab restore in [Agents Notes](../../crates/agentnotes/src/app.rs). |
| `1494c662` | **Regression** `ignores_macos_launchservices_psn_and_accepts_top_level_vault_flag` in the [Notes CLI](../../crates/agentnotes/src/cli.rs), plus the PNG and preview tests above. |
| `7d295003` | **Regression** `nova_nota_action_creates_and_opens_note_without_reentrant_panic` in [Agents Notes](../../crates/agentnotes/src/app.rs) and `inline_math_renders_complete_formula_without_linebreaks` in [preview math](../../crates/agentnotes/src/preview/math.rs). |
| `a74a5017` | **Regression** `disk_spelling_never_descends_into_symlinked_folder` in [Notes import](../../crates/notes_core/src/import/mod.rs). |
| `0027416c` | **Property** `import_case_variants_keep_both_existing_notes` checks the observable result of path reuse. **Property** `reuse_only_resolves_plausible_aliases` rejects mismatches and symlinks before lookup. |
| `c2cef909` | **Property** `import_case_variants_keep_both_existing_notes` checks reuse success. **Property** `reuse_only_resolves_plausible_aliases` refuses an unresolved alias. |
| `56b1ba8a` | **Property** `import_case_variants_keep_both_existing_notes` varies nested folder spelling and input order. |
| `79a8946f` | **Property** `edits_retain_all_live_formulas_and_only_schedule_missing_ones` in the [asset planner](../../crates/agentnotes/src/preview/assets.rs) retains live keys even beyond the former cap. |
| `451d6159` | **Docs only**. The change records the math cache fix in the changelog. |
| `d27077e3` | **Model** [PreviewAssets](preview-assets/README.md) and the planner property above cover the new policy. Every formula in the parsed note stays live regardless of scroll position. |
| `474e4be0` | **Regression** `duplicate_creates_numbered_copies_and_refuses_symlinks` checks file mode. **Property** `colon_entities_only_affect_the_scheme` covers numeric colons. `duplicate_checks_the_lock_before_reading_and_keeps_folder_mode` also checks that duplication leaves the parent mode unchanged. This is a guard on existing behavior. |
| `1bff89b5` | **Model** [PreviewSync](preview-sync/PreviewSync.tla) checks index ownership and [PreviewAssets](preview-assets/README.md) checks batch IDs. **Regression** `formatting_requires_a_full_editor` checks all eight actions. |
| `f1b85e15` | **Model** PreviewSync and PreviewAssets cover stale index and math completion. **Property** `colon_entities_only_affect_the_scheme` varies prefix, path and query. |
| `22935659` | **Model** PreviewSync checks stale navigation. **Property** the asset planner checks convergence above 256 formulas. |
| `e73574a1` | **Model** PreviewSync and PreviewAssets check stale link navigation and worker invalidation. **Model** [VaultDuplicate](vault-duplicate/README.md) checks lock ordering alongside `duplicate_checks_the_lock_before_reading_and_keeps_folder_mode`. |
| `c13fee46` | **Regression** `duplicate_creates_numbered_copies_and_refuses_symlinks` in [Notes operations](../../crates/agentnotes/src/ops.rs) covers duplicate confinement. |
| `d0c98f86` | **Property** `wrapping_a_plain_selection_twice_restores_text_and_selection` and `formatting_clips_out_of_bounds_and_partial_utf8_offsets`. **Regression** `inline_emphasis_wraps_and_toggles_off_with_utf8` in [Notes formatting](../../crates/agentnotes/src/format.rs) and `new_command_rejects_oversized_text` in the [Notes CLI](../../crates/agentnotes/src/cli.rs). The feature commit meets the ledger's subject filter. |
| `1df3fa81` | **Model** [MutQueueGuardNoGen](external-monitor/MutQueueGuardNoGen.cfg) checks the monitor invariant. **Property** `backup_names_require_ascii_dates_and_lowercase_hex_at_every_position` checks Unicode in backup names. |
| `23dac50b` | **Regression** `upgrade_stylers_from_model_backs_up_newer_revision_after_stale_backup` in [themes](../../crates/tessera/src/themes.rs). **Model** [ExternalMonitor](external-monitor/ExternalMonitor.tla) and [VaultMove](vault-move/VaultMove.tla). |
| `57e98660` | **Regression** `upgrade_stylers_from_model_refuses_non_regular_backup_path` in [themes](../../crates/tessera/src/themes.rs) and `matches_word_boundaries_handles_overlapping_hyphenated_needle` in [results](../../crates/tessera/src/results.rs). |
| `20d71787` | **Regression** `write_observed_guarded_undo_preserves_third_writer_after_swap` in [settings](../../crates/safe_save/src/settings.rs) and `heading_inside_list_keeps_inline_code_in_heading_and_toc` in [Notes preview](../../crates/agentnotes/src/preview/parse.rs). |
| `8183bcec` | **Regression** `merge_stylers_decodes_xml_character_references_in_keys_and_model_date` and `merge_stylers_rejects_clone_exceeding_max_file_bytes` in [stylers](../../crates/npp_core/src/formats/stylers.rs), plus `upgrade_stylers_from_model_preserves_concurrent_save` in [themes](../../crates/tessera/src/themes.rs). |
| `f85cf832` | **Regression** `merge_stylers_bounds_large_indentation_without_oom_amplification` in [stylers](../../crates/npp_core/src/formats/stylers.rs) and `math_mglyph_never_reads_or_embeds_local_file_in_render_or_png_export` in [Notes export](../../crates/agentnotes/src/export/mod.rs). |
| `d0f7cc25` | **Property** `integer_and_column_sorts_never_panic_and_return_valid_permutation` generates reversed column bounds. |
| `1b685dba` | **Regression** `handing_on_guard_resets_on_panic` in [clipboard history](../../crates/tessera/src/panels/clipboard_history.rs). **Model** [CloseRescue](close-rescue/CloseRescue.tla), [ExternalMonitor](external-monitor/ExternalMonitor.tla), and [MacroPlayback](macro-playback/MacroPlayback.tla). |

## Beta 11 properties and models

- **Properties (`npp_core`)**: `backward_simd_matches_reference` in [plain search](../../crates/npp_core/src/search/plain.rs), `backward_plain_search_keeps_bounds_and_parity_across_unicode_and_split` and `finder_block_handles_newlines_and_utf16_offsets` in [bug ledger properties](../../crates/npp_core/tests/bug_ledger_properties.rs).
- **Properties (`agentnotes_ios_core`)**: `inspect_headings_and_stats_match_reference`, `scan_vault_keeps_snippet_bounds_and_parity`, `path_and_stem_confinement_rejects_escapes_and_reserved`, and `bound_save_round_trip_and_conflict_detection` in [Agents Notes iOS properties](../../crates/agentnotes_ios_core/tests/properties.rs).
- **Models (`TLA+ / everystate`)**: [RegistryCache](registry-cache/README.md) (conditional HTTP `If-None-Match` / `304`), [AgentNotesIosEditor](agentnotes-ios-editor/README.md) (queued drain flush & generation-fenced inspect/reload), and [AgentNotesIosLibrary](agentnotes-ios-library/README.md) (vault/scan generation & selection flush before mutations).

## Beta 12 fixes

Each regression test failed when its fix was taken out, except the one for unclosed links, whose old and
new times are in [the beta 12 record](../specs/perf-hillclimb/beta-12.md). The app tests failed in
[run 50974441842](https://github.com/mneves75/tessera/actions/runs/50974441842).

| Fault | Evidence |
| --- | --- |
| Stop ended an idle pi instead of the agent that was starting, and hid itself while the agent worked | **Model** [AiPanel](ai-panel/README.md), with the shipped version as three violating configurations. **Regression** `stop_ends_an_agents_start_beside_an_idle_pi` and `an_idle_pi_does_not_end_an_agents_request`. |
| Text typed while a note moved to the Trash was closed unsaved | **Regression** `text_typed_while_a_note_moves_is_kept` and `a_note_in_the_trash_closes_with_the_check` in [library](../../crates/agentnotes/src/library.rs). |
| Saving on iOS removed a byte order mark | **Regression** `saving_keeps_the_notes_byte_order_mark`, which also holds a marked note to the size it can be read back at. |
| A new title could hold characters that end a link, which broke the links to the note | **Regression** `a_title_that_would_break_the_links_to_it_is_refused`. |
| `TRASH/` counted as a note folder, and iOS let you create `Files/` beside `files/` | **Property** `scan_vault_keeps_snippet_bounds_and_parity`. **Regression** `a_trash_folder_in_any_case_holds_no_notes`. |
| Unclosed `[[` before a `]]` took quadratic time | **Property** `links_are_the_ones_a_rescan_finds`, against beta 11's scan. **Regression** `unclosed_links_take_linear_time`. |
| npm's error code was cut from long messages, so the fallback to an older version did not run | **Regression** `a_failed_npm_run_names_npms_error_code`. |
| Zed 1.33's default store downloads Node | **Regression** `npm_is_refused_and_node_is_never_installed`. |
| Two first signings stored two keys | **Regression** `two_first_uses_share_one_key`. |
| The backup's ACL was tested only on code that nothing called | **Regression** `a_copy_carries_its_sources_acl`, now on the live path. It fails when the source's ACL is not passed. |
| A stopped agent that never answered its prompt kept running and held its home | **Regression** `stop_ends_an_agent_that_never_answers`. |
| Of notes that share a title, a link could open one that cannot be read | **Regression** `links_resolve_from_names_as_they_do_from_the_index`. |
