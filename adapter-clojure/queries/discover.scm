; discover.scm — Match deftest and deftest- forms for test discovery
;
; Captures:
;   @test_item — the full (deftest ...) or (deftest- ...) list expression
;   @test_name — the deftest symbol's name (the required `name` field,
;                a sym_name node)
;
; Handles:
;   - (deftest name ...)
;   - (deftest- name ...)
;   - (deftest ^:meta name ...) — reader metadata (testaruda-yly9)
;
; Reader metadata (^:kw, ^{:map}, #^old) is PART of the sym_lit node in
; tree-sitter-clojure (sym_lit = repeat(metadata_lit) + symbol), so
; capturing the whole sym_lit would leak `^:meta ` into the test name.
; Capturing the required `name` field yields the bare symbol instead.
; For a metadata-free symbol, sym_name spans exactly the sym_lit text,
; so plain deftests capture identically to the previous whole-node form.
;
; The (Test) suffix appended in cmd_discover is the adapter's node_id
; convention — discover ids stay symmetric with ingest's failure
; attribution (`ns::name(Test)`).
;
; Ignores via tree-sitter (no custom logic needed):
;   - comments, #_ discard forms, reader conditionals, strings with parens
(list_lit
  value: (sym_lit) @_deftest
  (#match? @_deftest "^(deftest|deftest-)$")
  .
  value: (sym_lit
           name: (sym_name) @test_name)) @test_item
