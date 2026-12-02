-- numbers.lua: filter 3 of the kit's pipeline. Numbers what a reader refers
-- to, in document order, and resolves every cross-reference:
--
--   # Heading               Section 1, 1.1, ...; after the heading with class
--                           `appendix`, Appendix A, A.1, ...; `.unnumbered` skips
--   ::: {.stanza #lst:x}    Stanza 1, 2, ... (drawn stanzas included)
--   a table with a caption  Table 1, 2, ... (the id from `: caption {#tbl:x}`)
--   a figure (or generated figure)   Figure 1, 2, ...
--   ::: {.proposition}      Proposition 1, 2, ...
--   @lst:x, @tbl:x, ...     a link to the element, labeled "Stanza 3"
--
-- Each numbered element gets the attributes `number` ("3", "A.1") and `label`
-- ("Stanza 3"), and both writers print those, so the PDF and the site show
-- the same numbers: LaTeX's own counters are not used. An unknown reference
-- or an id given twice fails the run. With -M numbers=<file>, the labels are
-- written there as JSON, for the check that both outputs agree.

local stringify = pandoc.utils.stringify

local errors = {}
local labels = {} -- id -> label
local counters = { stanza = 0, table = 0, figure = 0, proposition = 0 }
local sections = {} -- current section numbers by level
local appendix = false
local appendix_letter = 0

local function fail(what)
  table.insert(errors, what)
end

local function has_class(el, class)
  for _, c in ipairs(el.classes) do
    if c == class then
      return true
    end
  end
  return false
end

local function register(el, kind, number)
  local label = kind .. " " .. number
  el.attributes.number = number
  el.attributes.label = label
  local id = el.identifier
  if id ~= "" then
    if labels[id] then
      fail("the id `" .. id .. "` is given twice")
    end
    labels[id] = label
  end
end

local function next_of(kind)
  counters[kind] = counters[kind] + 1
  return tostring(counters[kind])
end

-- `: caption {#tbl:x}` stays text in pandoc 3.7; the id moves to the table.
local function table_id(t)
  local blocks = t.caption.long
  local last = blocks[#blocks]
  if not last or not last.content then
    return
  end
  local inlines = last.content
  local tail = inlines[#inlines]
  if tail and tail.t == "Str" then
    local id = tail.text:match("^{#(tbl:[%w_:%-]+)}$")
    if id then
      inlines:remove(#inlines)
      while #inlines > 0 and (inlines[#inlines].t == "Space" or inlines[#inlines].t == "SoftBreak") do
        inlines:remove(#inlines)
      end
      if t.identifier ~= "" and t.identifier ~= id then
        fail("a table has two ids: " .. t.identifier .. " and " .. id)
      end
      t.identifier = id
    end
  end
end

local function section(header)
  if has_class(header, "appendix") then
    appendix = true
    sections = {}
  end
  if has_class(header, "unnumbered") then
    if header.identifier ~= "" and header.identifier:match("^sec:") then
      fail("the unnumbered heading `" .. header.identifier .. "` cannot be referenced by number")
    end
    return
  end
  local level = header.level
  if level == 1 and appendix then
    appendix_letter = appendix_letter + 1
    sections = { string.char(64 + appendix_letter) }
  else
    sections[level] = (sections[level] or 0) + 1
    for l = level + 1, 6 do
      sections[l] = nil
    end
    for l = 1, level - 1 do
      sections[l] = sections[l] or (appendix and string.char(64 + appendix_letter) or 0)
    end
  end
  local parts = {}
  for l = 1, level do
    table.insert(parts, tostring(sections[l]))
  end
  register(header, appendix and "Appendix" or "Section", table.concat(parts, "."))
end

local visit

local function visit_blocks(blocks)
  for _, b in ipairs(blocks) do
    visit(b)
  end
end

visit = function(b)
  if b.t == "Header" then
    section(b)
  elseif b.t == "Div" then
    if has_class(b, "stanza") then
      register(b, "Stanza", next_of("stanza"))
    elseif has_class(b, "proposition") then
      register(b, "Proposition", next_of("proposition"))
    end
    visit_blocks(b.content)
  elseif b.t == "Table" then
    table_id(b)
    if #b.caption.long > 0 then
      register(b, "Table", next_of("table"))
    elseif b.identifier ~= "" then
      fail("the table `" .. b.identifier .. "` has an id but no caption")
    end
  elseif b.t == "Figure" then
    register(b, "Figure", next_of("figure"))
  elseif b.t == "BulletList" or b.t == "OrderedList" then
    for _, item in ipairs(b.content) do
      visit_blocks(item)
    end
  elseif b.t == "BlockQuote" then
    visit_blocks(b.content)
  end
end

local function resolve(cite)
  local out = pandoc.Inlines({})
  for i, c in ipairs(cite.citations) do
    local label = labels[c.id]
    if not label then
      fail("@" .. c.id .. " refers to nothing")
      return nil
    end
    if i > 1 then
      out:insert(pandoc.Str(", "))
    end
    local kind, number = label:match("^(%S+) (.+)$")
    out:insert(pandoc.Link({ pandoc.Str(kind), pandoc.Str("\u{00A0}"), pandoc.Str(number) }, "#" .. c.id))
  end
  return out
end

-- A code block's `gap` text is Markdown in an attribute, which the walk
-- does not see: its references become the labels themselves.
local function resolve_gap(block)
  local gap = block.attributes.gap
  if not gap then
    return nil
  end
  block.attributes.gap = gap:gsub("@([%w_:%-]*[%w_])", function(id)
    if not labels[id] then
      fail("@" .. id .. " (in a gap) refers to nothing")
      return "@" .. id
    end
    return (labels[id]:gsub(" ", "\u{00A0}"))
  end)
  return block
end

function Pandoc(doc)
  visit_blocks(doc.blocks)
  doc = doc:walk({ Cite = resolve, CodeBlock = resolve_gap })

  local out = doc.meta.numbers and stringify(doc.meta.numbers)
  if out then
    local fh = assert(io.open(out, "w"))
    fh:write(pandoc.json.encode(labels))
    fh:close()
    doc.meta.numbers = nil
  end

  if #errors > 0 then
    table.sort(errors)
    for _, e in ipairs(errors) do
      io.stderr:write("numbers: ", e, "\n")
    end
    error(string.format("numbers: %d problem(s)", #errors))
  end
  return doc
end
