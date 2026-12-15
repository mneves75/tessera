# 02 — `.workspace` (the Project panels)

Owner of the format in Notepad++ v8.9.9: `ProjectPanel` (`pp:` is
`PowerEditor/src/WinControls/ProjectPanel/ProjectPanel.cpp`), read by `openWorkSpace` and
`buildTreeFrom`, written by `writeWorkSpace` and `buildProjectXml`, saved by
`NppXml::saveFileProject` (`src/NppXml.h:93-95`). Tessera's code is `npp_core::project`; the
panels that use it are [07-panels.md](../07-panels.md). No Windows oracle has checked these rules
yet: every row is unverified against the reference build.

Tessera applies its shared attribute and namespace bounds before parsing workspace XML, with
the workspace depth limit from PRJ-FMT-5.

## Shape

```xml
<NotepadPlus>
    <Project name="Web &amp; API">
        <Folder name="src">
            <File name="src/index.html" />
            <Folder name="empty" />
        </Folder>
        <File name="/etc/hosts" />
    </Project>
    <Project name="Second" />
</NotepadPlus>
```

A workspace holds projects; a project holds folders and files in order; a folder holds folders and
files. Only files carry a path. The tree's root shows the workspace file's name.

## Rules

| Id | Rule | Source | Test |
|---|---|---|---|
| PRJ-FMT-1 | Reading needs a `<NotepadPlus>` root with a first `<Project>` child, or the file is refused; every `<Project>` sibling is read; under a project or folder only `<Folder>` and `<File>` count, others are skipped with their content; a missing `name` reads as empty; attributes load with pugixml's defaults (`parse_wconv_attribute`: a raw tab or line break becomes a space, an escaped one stays) | pp:341-389, :548-613, `src/NppXml.h:39-41` | `reading_needs_the_root_and_a_project_and_skips_the_rest` |
| PRJ-FMT-2 | Writing has no declaration, indents four spaces per level, closes an element with no children as `<X name="…" />`, escapes `&` `<` `>` `"` (other control characters as `&#N;`), and ends lines CRLF (`format_save_file_text` on Windows); a workspace with no project is `<NotepadPlus />` | pp:416-498, `src/NppXml.h:93-95` | `a_workspace_reads_and_writes_back_byte_for_byte` |
| PRJ-FMT-3 | A file is written relative to the workspace file's folder when that folder's text occurs anywhere in its path: the text after the folder's length, less one leading separator, with no check that the folder ends at a separator (`/w/projX/d.txt` beside `/w/proj/` writes `X/d.txt`); otherwise its full path. A relative name reads appended to that folder, `.` and `..` resolved (`PathAppend`) | pp:533-546, :615-625 | `paths_are_relative_to_the_workspace_folder_with_notepad_plus_pluss_quirks` |
| PRJ-FMT-4 | A file's label is its name after the last `\` or `/` | pp:589 | same |
| PRJ-FMT-5 | Tessera's addition, Notepad++ has no limit: an element nested deeper than 256 levels (`MAX_DEPTH`, `<NotepadPlus>` being level 1) refuses the whole file, which the panel reports as not a valid project file, naming it, and leaves the tree as it was. A tree deeper than that is not written: the save fails and says so. Refusing, not truncating, keeps a save from silently dropping what a file held | none (hardening) | `a_workspace_nested_past_the_cap_is_refused` |
| PRJ-FMT-6 | A file that ends before every element is closed is refused like any file that is not a workspace, as pugixml's load refuses it (`status_end_element_mismatch` when the last tag is still open): a cut-short file never reads as the projects it held so far | `src/pugixml/pugixml.cpp:3586-3587`, `src/NppXml.h:39-41`, pp:357-360 | `a_truncated_workspace_is_refused` |
| PRJ-FMT-7 | Tessera's addition, Notepad++ has no limit: a workspace file larger than 16 MiB (`MAX_FILE_BYTES`) is refused before it is read, and one that grows past it while read is refused too; the panel reports it as not a valid project file. The file is read and parsed off the UI thread. Opening reads only the workspace file: none of the files it names opens, and absolute and `..` names stay allowed, as in Notepad++ (PRJ-FMT-3) | none (hardening) | `read_bound_at_most_refuses_a_file_past_its_cap`, `a_project_panel_opens_edits_and_saves_a_workspace` |
| PRJ-ADD-2 | Add Files from Directory adds each subfolder that is not hidden as a folder, recursively, then the folder's files, hidden ones included; Tessera stops at the levels left under the cap, leaving deeper subfolders and their files out | pp:1311-1366 | `a_directory_adds_its_visible_folders_then_its_files`, `a_directory_walk_stops_at_its_level_budget` |

## Deviations

- Paths use `/`. A workspace written on Windows keeps its `\` names, which do not resolve here.
- "Hidden" is a name that starts with a dot (Windows: `FILE_ATTRIBUTE_HIDDEN`), and entries come in
  case-insensitive name order (NTFS's order).
- The file is written as UTF-8 without a byte order mark through `safe_save` behind Tessera's file door (ADR 0018), as pugixml writes it.
- UNC paths and their network warning (pp:571-587) have no macOS counterpart.
