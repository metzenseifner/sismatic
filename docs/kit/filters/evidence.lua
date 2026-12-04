-- evidence.lua: filter 2 of the kit's pipeline. Fills the unit from its
-- evidence (a JSON file of { evidence, values, tables } that the unit's
-- evidence/default.nix builds):
--
--   ```{evidence="M1"}```          the text of evidence M1; its tint-* and frame
--                                  tokens must each occur once in it
--   []{.value of="crates"}         the value; with content, the content must equal it
--   [text]{.quote of="M4"}         the text must occur in evidence M4 (span or code)
--   ::: {.generated of="x"}        table x, the figure `kinds`, or the legend of
--                                  the front matter's roles (`role-legend`)
--
-- An id the JSON lacks fails the run, and so does an id of the JSON that the
-- unit never uses (`-M figure-ids=<file>` adds the ids the figures use), so
-- the evidence holds what the guide shows and nothing else.
--
-- Metadata, set by the build with -M: evidence (the JSON), figure-ids.

package.path = pandoc.path.directory(PANDOC_SCRIPT_FILE) .. "/?.lua;" .. package.path
local anchor = require("anchor")
local stringify = pandoc.utils.stringify

local data
local errors = {}
local used = { evidence = {}, values = {}, tables = {} }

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

local function lookup(kind, id)
  local v = data[kind][id]
  if v == nil then
    fail(string.format("%s `%s` is not in the evidence", kind, id))
    return nil
  end
  used[kind][id] = true
  return v
end

local function check_tokens(block, where)
  for name, value in pairs(block.attributes) do
    if name:match("^tint%-") or name == "frame" then
      for token in (value .. "|"):gmatch("(.-)|") do
        local ok, err = anchor.token(block.text, token)
        if not ok then
          fail(where .. ": " .. name .. " " .. err)
        end
      end
    end
  end
end

-- A value typeset as code; a list ("a, b") as one code span per item, so a
-- line may break between items.
local function code_value(v)
  local out = pandoc.Inlines({})
  for item in (v .. ", "):gmatch("(.-), ") do
    if #out > 0 then
      out:insert(pandoc.Str(","))
      out:insert(pandoc.Space())
    end
    out:insert(pandoc.Code(item))
  end
  return out
end

local function quote_of(id, text)
  local hay = lookup("evidence", id)
  if hay and not hay:find(text, 1, true) then
    fail(string.format("evidence `%s` does not contain the quoted %q", id, text))
  end
end

-- Markdown of one cell, read as inlines.
local function cell(md)
  local blocks = pandoc.read(md, "markdown").blocks
  if #blocks == 0 then
    return {}
  end
  return { pandoc.Plain(blocks[1].content) }
end

local function caption_of(div)
  for _, b in ipairs(div.content) do
    if b.t == "Div" and has_class(b, "caption") then
      return b.content
    end
  end
  return {}
end

-- Relative column widths from the longest cell of each column, once the
-- table is too wide for natural widths; otherwise LaTeX sets one line per
-- cell and a long table runs past the margin.
local function visible(md)
  return #md:gsub("{%.[^}]*}", ""):gsub("[`*]", "")
end

local function widths(spec)
  local longest, total = {}, 0
  for c = 1, #spec.header do
    local w = visible(spec.header[c])
    for _, r in ipairs(spec.rows) do
      w = math.max(w, visible(r[c] or ""))
    end
    -- A floor, so a column of short ids still holds its header.
    longest[c] = math.max(w, 8)
    total = total + longest[c]
  end
  if total <= 80 then
    return nil
  end
  -- At least 8% of the line for every column, taken from the wide ones.
  local out, floor, short, rest = {}, 0.08, 0, 0
  for c = 1, #spec.header do
    out[c] = longest[c] / total
    if out[c] < floor then
      short = short + (floor - out[c])
    else
      rest = rest + out[c]
    end
  end
  for c = 1, #spec.header do
    out[c] = out[c] < floor and floor or out[c] * (1 - short / rest)
  end
  return out
end

local function make_table(spec, div)
  local ncols = #spec.header
  local colspecs = {}
  local w = widths(spec)
  for c = 1, ncols do
    table.insert(colspecs, { pandoc.AlignDefault, w and w[c] or nil })
  end
  local head_cells = {}
  for _, h in ipairs(spec.header) do
    table.insert(head_cells, pandoc.Cell(cell(h)))
  end
  local rows = {}
  for _, r in ipairs(spec.rows) do
    local cells = {}
    for _, c in ipairs(r) do
      table.insert(cells, pandoc.Cell(cell(c)))
    end
    table.insert(rows, pandoc.Row(cells))
  end
  local t = pandoc.Table(
    pandoc.Caption(caption_of(div)),
    colspecs,
    pandoc.TableHead({ pandoc.Row(head_cells) }),
    { { attr = pandoc.Attr(), body = rows, head = {}, row_head_columns = 0 } },
    pandoc.TableFoot()
  )
  t.identifier = div.identifier
  return t
end

local meta_roles

local function legend(div)
  local rows = {}
  for _, r in ipairs(meta_roles or {}) do
    local key = stringify(r.key)
    table.insert(rows, {
      "`" .. stringify(r.token) .. "`{.role-" .. key .. "}",
      key,
      pandoc.write(pandoc.Pandoc({ pandoc.Plain(r.meaning) }), "markdown"),
    })
  end
  return make_table({ header = { "Token", "Role", "Meaning" }, rows = rows }, div)
end

local filter = {
  CodeBlock = function(block)
    local id = block.attributes.evidence
    if not id then
      return nil
    end
    if block.text ~= "" then
      fail("an evidence block must be empty in the source: " .. id)
      return nil
    end
    local text = lookup("evidence", id)
    if not text then
      return nil
    end
    block.text = text
    check_tokens(block, "evidence " .. id)
    return block
  end,

  Span = function(span)
    local id = span.attributes.of
    if has_class(span, "value") then
      local v = lookup("values", id)
      if not v then
        return nil
      end
      if #span.content == 0 then
        -- `.code`: a value that is code, such as a Nix list, typeset as code
        if has_class(span, "code") then
          return code_value(v)
        end
        span.content = { pandoc.Str(v) }
        return span
      end
      local written = anchor.unsmart(span.content)
      if written ~= v then
        fail(string.format("value `%s`: the guide says %q, the repository gives %q", id, written, v))
      elseif has_class(span, "code") then
        return code_value(v)
      end
    elseif has_class(span, "quote") and id then
      quote_of(id, anchor.unsmart(span.content))
    end
  end,

  Code = function(code)
    if has_class(code, "quote") and code.attributes.of then
      quote_of(code.attributes.of, code.text)
    end
  end,

  Div = function(div)
    if not has_class(div, "generated") then
      return nil
    end
    local id = div.attributes.of
    if id == "role-legend" then
      return legend(div)
    end
    if id == "kinds" then
      local image = pandoc.Image({}, "figures/kinds.tex")
      return pandoc.Figure({ pandoc.Plain({ image }) }, pandoc.Caption(caption_of(div)), pandoc.Attr(div.identifier))
    end
    local spec = lookup("tables", id)
    if spec then
      return make_table(spec, div)
    end
  end,
}

function Pandoc(doc)
  local path = stringify(doc.meta.evidence or "")
  if path == "" then
    error("evidence.lua: set -M evidence=<evidence.json>")
  end
  local fh = assert(io.open(path))
  data = pandoc.json.decode(fh:read("a"), false)
  fh:close()
  meta_roles = doc.meta.roles

  doc = doc:walk(filter)

  -- Ids the figures use, one per line, as kind:id.
  local figure_ids = stringify(doc.meta["figure-ids"] or "")
  if figure_ids ~= "" then
    for line in io.lines(figure_ids) do
      local kind, id = line:match("^(%a+):(.+)$")
      if kind then
        lookup(kind, id)
      end
    end
  end

  for kind, entries in pairs(data) do
    for id in pairs(entries) do
      if not used[kind][id] then
        fail(string.format("%s `%s` is in the evidence but the guide never uses it", kind, id))
      end
    end
  end

  if #errors > 0 then
    table.sort(errors)
    for _, e in ipairs(errors) do
      io.stderr:write("evidence: ", e, "\n")
    end
    error(string.format("evidence: %d problem(s)", #errors))
  end
  doc.meta.evidence = nil
  doc.meta["figure-ids"] = nil
  return doc
end
