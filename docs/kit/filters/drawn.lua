-- drawn.lua: the stage both writers share after numbering. It turns every
-- drawn stanza (`::: {.stanza .drawn}`) into a TikZ file, figures/<id>.tex,
-- and leaves in its place a stanza holding only that file and its caption:
-- the PDF inputs the file, the site shows the SVG compiled from it, so the
-- drawing is made once. It also writes figures/roles.tex, the role registry
-- of the front matter, which the PDF and every figure compile load.
--
-- A drawn stanza's code blocks are laid out line by line with their line
-- numbers (an excerpt's own, or 1, 2, ... for evidence). Its marks:
--   tint-<role>   tint the token, and a brace with the role's token over the
--                 first tinted token of each role
--   frame         a gray frame around fixed text
--   ::: leaders   a list: the token as inline code, then the label of a line
--                 that drops from the token and runs right to the label
--   ::: braces    a list: the token, then the value a gray brace above it shows
-- Each token is found once in its block (anchor.token); two marks whose
-- ranges overlap without being equal fail the run.
--
-- Metadata, set by the build with -M: figures (the directory to write to).

package.path = pandoc.path.directory(PANDOC_SCRIPT_FILE) .. "/?.lua;" .. package.path
local anchor = require("anchor")
local stringify = pandoc.utils.stringify

local errors = {}
local tints = {} -- role key -> palette color
local figdir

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

local texinline = require("texinline")
local tt = texinline.tt
local latex_inlines = texinline.render

-- Byte offset of each line start in `text`, and the line of a byte offset.
local function line_starts(text)
  local starts = { 1 }
  for pos in text:gmatch("()\n") do
    table.insert(starts, pos + 1)
  end
  return starts
end
local function line_of(starts, pos)
  local line = 1
  for i, s in ipairs(starts) do
    if s <= pos then
      line = i
    end
  end
  return line
end

-- The label of a leader or brace item: the item's inlines after its first
-- inline code (the token), without a leading "is ".
local function item_token_and_label(item)
  local plain = item[1]
  if not plain or not plain.content then
    return nil
  end
  local inl = plain.content
  local i = 1
  while inl[i] and inl[i].t ~= "Code" do
    i = i + 1
  end
  if not inl[i] then
    return nil
  end
  local token = inl[i].text
  local rest = pandoc.Inlines({})
  for j = i + 1, #inl do
    rest:insert(inl[j])
  end
  while #rest > 0 and (rest[1].t == "Space" or rest[1].t == "SoftBreak") do
    rest:remove(1)
  end
  if #rest > 0 and rest[1].t == "Str" and rest[1].text == "is" then
    rest:remove(1)
    while #rest > 0 and rest[1].t == "Space" do
      rest:remove(1)
    end
  end
  return token, rest
end

local function list_items(div)
  for _, b in ipairs(div.content) do
    if b.t == "BulletList" then
      return b.content
    end
  end
  return {}
end

local function draw(div)
  local blocks, leaders, braces, caption = {}, {}, {}, nil
  for _, b in ipairs(div.content) do
    if b.t == "CodeBlock" then
      table.insert(blocks, b)
    elseif b.t == "Div" and has_class(b, "leaders") then
      leaders = list_items(b)
    elseif b.t == "Div" and has_class(b, "braces") then
      braces = list_items(b)
    elseif b.t == "Div" and has_class(b, "caption") then
      caption = b
    end
  end
  local id = div.identifier
  local name = id:gsub("[^%w%-]", "-")
  local where = "drawn stanza " .. id

  -- Every line of every block, with its number, and the marks on it.
  local lines = {} -- { block, n, text, marks = { {s, len, kind, ...} } }
  local first_of_block = {}
  local longest = 0
  local role_braced = {}
  local mark_no = 0

  local function add_marks(block, b_index, base_line)
    local text = block.text
    local starts = line_starts(text)
    local function place(token, make)
      local at, len = anchor.token(text, token)
      if not at then
        fail(where .. ": " .. len)
        return
      end
      local l = line_of(starts, at)
      local col = at - starts[l]
      local line = lines[base_line + l - 1]
      if col + len > #line.text then
        fail(where .. ": token " .. token .. " spans two lines")
        return
      end
      for _, m in ipairs(line.marks) do
        if m.s == col and m.len == len then
          make(m)
          return
        end
        if col < m.s + m.len and m.s < col + len then
          fail(where .. ": the marks on " .. token .. " overlap another mark")
          return
        end
      end
      mark_no = mark_no + 1
      local m = { s = col, len = len, node = "m" .. mark_no }
      table.insert(line.marks, m)
      make(m)
    end
    for attr, value in pairs(block.attributes) do
      local key = attr:match("^tint%-(.+)$")
      if key or attr == "frame" then
        for token in (value .. "|"):gmatch("(.-)|") do
          place(token, function(m)
            if key then
              m.tint = key
            else
              m.frame = true
            end
          end)
        end
      end
    end
    return place
  end

  local places = {}
  for b_index, block in ipairs(blocks) do
    local first = tonumber(block.attributes["first-line"]) or 1
    first_of_block[b_index] = #lines + 1
    local n = 0
    for line in (block.text .. "\n"):gmatch("(.-)\n") do
      table.insert(lines, { block = b_index, n = first + n, text = line, marks = {} })
      longest = math.max(longest, #line)
      n = n + 1
    end
    places[b_index] = add_marks(block, b_index, first_of_block[b_index])
  end

  -- Leaders and braces name tokens of the stanza's one block.
  if (#leaders > 0 or #braces > 0) and #blocks ~= 1 then
    fail(where .. ": leaders and braces need a stanza of one code block")
  else
    for _, item in ipairs(leaders) do
      local token, label = item_token_and_label(item)
      if not token then
        fail(where .. ": a leader item must start with its token as inline code")
      else
        places[1](token, function(m)
          m.leaders = m.leaders or {}
          table.insert(m.leaders, latex_inlines(label))
        end)
      end
    end
    for _, item in ipairs(braces) do
      local token, label = item_token_and_label(item)
      if not token then
        fail(where .. ": a brace item must start with its token as inline code")
      else
        places[1](token, function(m)
          m.value = latex_inlines(label)
        end)
      end
    end
  end

  -- Layout: a line with a brace above it gets room above; a line with
  -- leaders gets room below, one step per leader.
  local size = longest > 96 and "\\fontsize{6.6}{9.4}" or "\\fontsize{8}{10.6}"
  local out = {
    "% Generated by docs/kit/filters/drawn.lua from the drawn stanza " .. id .. ".",
    "\\begingroup",
    size .. "\\selectfont\\settowidth\\cw{\\ttfamily M}\\ttfamily\\frenchspacing",
    "\\hspace*{14pt}\\vbox{%",
  }
  local overlay = {}
  local prev_block
  for li, line in ipairs(lines) do
    if prev_block and line.block ~= prev_block then
      local gap = blocks[line.block].attributes.gap
      if gap then
        local gap_tex = latex_inlines(pandoc.read(gap, "markdown").blocks[1].content)
        table.insert(out, string.format("\\fold{%d}{%d}{0}{%s}", lines[li - 1].n + 1, line.n - 1, gap_tex))
      end
    end
    prev_block = line.block
    table.sort(line.marks, function(a, b)
      return a.s < b.s
    end)
    local above, leader_count = false, 0
    for _, m in ipairs(line.marks) do
      if m.value or (m.tint and not role_braced[m.tint]) then
        above = true
      end
      if m.tint and not role_braced[m.tint] then
        role_braced[m.tint] = true
        m.capr = true
      end
      leader_count = leader_count + #(m.leaders or {})
    end
    if above then
      table.insert(out, "\\vskip 1.5em")
    end
    local parts, pos = {}, 0
    for _, m in ipairs(line.marks) do
      table.insert(parts, tt(line.text:sub(pos + 1, m.s)))
      table.insert(parts, "\\M{" .. name .. "-" .. m.node .. "}{" .. tt(line.text:sub(m.s + 1, m.s + m.len)) .. "}")
      pos = m.s + m.len
    end
    table.insert(parts, tt(line.text:sub(pos + 1)))
    table.insert(out, "\\codeline{" .. line.n .. "}{" .. table.concat(parts) .. "}")
    if leader_count > 0 then
      table.insert(out, string.format("\\vskip %.1fem", 0.4 + 1.2 * leader_count))
    end
    -- Leaders of a line: the rightmost token gets the shortest drop.
    local drop = 0
    for k = #line.marks, 1, -1 do
      local m = line.marks[k]
      for _, label in ipairs(m.leaders or {}) do
        drop = drop + 1
        table.insert(overlay, string.format("  \\leader{%s-%s}{%.1fem}{%s}{}", name, m.node, 1.2 * drop - 0.2, label))
      end
    end
    for _, m in ipairs(line.marks) do
      local node = name .. "-" .. m.node
      if m.tint then
        local color = tints[m.tint]
        if not color then
          fail(where .. ": role `" .. m.tint .. "` is not declared")
        else
          table.insert(overlay, 1, "  \\tint{" .. node .. "}{" .. color .. "}")
        end
        if m.capr then
          table.insert(overlay, "  \\capr{" .. node .. "}{" .. m.tint .. "}")
        end
      end
      if m.frame then
        table.insert(overlay, "  \\gframe{" .. node .. "}")
      end
      if m.value then
        table.insert(overlay, "  \\valbracenode{" .. node .. "}{" .. m.value .. "}")
      end
    end
  end
  table.insert(out, "}%")
  table.insert(out, "\\begin{tikzpicture}[remember picture,overlay]")
  for _, o in ipairs(overlay) do
    table.insert(out, o)
  end
  table.insert(out, "\\end{tikzpicture}%")
  table.insert(out, "\\endgroup")

  local path = figdir .. "/" .. name .. ".tex"
  local fh = assert(io.open(path, "w"))
  fh:write(table.concat(out, "\n"), "\n")
  fh:close()

  local content = { pandoc.Plain({ pandoc.Image({}, "figures/" .. name .. ".tex") }) }
  if caption then
    table.insert(content, caption)
  end
  return pandoc.Div(content, div.attr)
end

local function roles_tex(meta)
  local out = { "% Generated by docs/kit/filters/drawn.lua from the front matter's roles." }
  for _, r in ipairs(meta.roles or {}) do
    local key = stringify(r.key)
    tints[key] = stringify(r.tint)
    local words = {}
    for _, w in ipairs(r.words or {}) do
      table.insert(words, stringify(w))
    end
    table.insert(out, string.format("\\defrole{%s}{%s}{%s}{%s}", key, tints[key], tt(stringify(r.token)),
      latex_inlines(r.meaning)))
    table.insert(out, string.format("\\rolewords{%s}{%s}", key, table.concat(words, ",")))
  end
  local fh = assert(io.open(figdir .. "/roles.tex", "w"))
  fh:write(table.concat(out, "\n"), "\n")
  fh:close()
end

function Pandoc(doc)
  figdir = stringify(doc.meta.figures or "")
  if figdir == "" then
    error("drawn.lua: set -M figures=<dir>")
  end
  roles_tex(doc.meta)
  doc = doc:walk({
    Div = function(div)
      if has_class(div, "stanza") and has_class(div, "drawn") then
        return draw(div)
      end
    end,
  })
  if #errors > 0 then
    table.sort(errors)
    for _, e in ipairs(errors) do
      io.stderr:write("drawn: ", e, "\n")
    end
    error(string.format("drawn: %d problem(s)", #errors))
  end
  doc.meta.figures = nil
  return doc
end
