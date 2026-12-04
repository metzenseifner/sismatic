-- latex.lua: the LaTeX writer's filter, after drawn.lua. Maps the dialect
-- onto studyunit.sty and pandoc's LaTeX writer:
--
--   boxes (tldr, keyidea, think, pitfall, answers)   the tcolorboxes of the sty
--   proposition, proof                               amsthm environments
--   ::: stanza                                       srcstanza: one lstlisting per
--                                                    code block, \srcfold between them,
--                                                    or the drawn stanza's TikZ file
--   a figure of figures/x.tex                        \input in a figure float
--   inlines                                          texinline.lua
--
-- Before every numbered element it sets LaTeX's counter to the number that
-- numbers.lua gave it, so LaTeX prints that number and never one of its own.

package.path = pandoc.path.directory(PANDOC_SCRIPT_FILE) .. "/?.lua;" .. package.path
local anchor = require("anchor")
local texinline = require("texinline")
local tt = texinline.tt

local errors = {}
local in_appendix = false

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

local function raw(s)
  return pandoc.RawBlock("latex", s)
end

-- The last component of a number as LaTeX's counter value before it: "3.2" -> 1, "A" -> 0.
local function counter_before(number)
  local last = number:match("([^.]+)$")
  local n = tonumber(last) or (last:byte() - 64)
  return n - 1
end

local function set_counter(name, el)
  return raw("\\setcounter{" .. name .. "}{" .. counter_before(el.attributes.number) .. "}")
end

local function caption_tex(blocks)
  for _, b in ipairs(blocks or {}) do
    if b.content then
      return texinline.render(b.content)
    end
  end
  return ""
end

local function caption_div(div)
  for _, b in ipairs(div.content) do
    if b.t == "Div" and has_class(b, "caption") then
      return b.content
    end
  end
end

local LANG = { toml = "TOML", nix = "Nix", rust = "Rust", out = "Out", console = "Out", text = "Out" }

-- One code block as an lstlisting: its own line numbers, the role words of
-- `.roles` tinted by listings, the tint-* tokens tinted through escapechar.
local function listing(block)
  local lang = "Out"
  for _, c in ipairs(block.classes) do
    lang = LANG[c] or lang
  end
  local text = block.text
  if text:find("§", 1, true) then
    fail("a code block contains §, the escape character of the listings")
  end
  local opts = { "language=" .. lang, "nolol", "aboveskip=0pt", "belowskip=0pt" }
  local first = block.attributes["first-line"]
  if first then
    table.insert(opts, "numbers=left")
    table.insert(opts, "firstnumber=" .. first)
  end
  if has_class(block, "roles") then
    table.insert(opts, "style=roles")
  end
  local longest = 0
  for line in (text .. "\n"):gmatch("(.-)\n") do
    longest = math.max(longest, utf8.len(line) or #line)
  end
  if longest > 100 then
    table.insert(opts, "basicstyle=\\ttfamily\\scriptsize")
  end
  -- The tinted tokens, inserted from the end so earlier offsets stay valid.
  local marks = {}
  for name, value in pairs(block.attributes) do
    local key = name:match("^tint%-(.+)$")
    if key then
      for token in (value .. "|"):gmatch("(.-)|") do
        local at, len = anchor.token(text, token)
        if at then
          table.insert(marks, { at = at, len = len, key = key })
        else
          fail(len)
        end
      end
    end
  end
  if #marks > 0 then
    table.insert(opts, "escapechar=§")
    table.sort(marks, function(a, b)
      return a.at > b.at
    end)
    for _, m in ipairs(marks) do
      local token = text:sub(m.at, m.at + m.len - 1)
      text = text:sub(1, m.at - 1) .. "§\\rl{" .. tt(token) .. "}{" .. m.key .. "}§" .. text:sub(m.at + m.len)
    end
  end
  return "\\begin{lstlisting}[" .. table.concat(opts, ",") .. "]\n" .. text .. "\n\\end{lstlisting}"
end

local function stanza(div)
  local out = { set_counter("lstlisting", div) }
  table.insert(out, raw("\\begin{srcstanza}{" .. caption_tex(caption_div(div)) .. "}{" .. div.identifier .. "}"))
  local prev
  for _, b in ipairs(div.content) do
    if b.t == "CodeBlock" then
      local first = tonumber(b.attributes["first-line"])
      if prev and b.attributes.gap and first then
        local gap = texinline.render(pandoc.read(b.attributes.gap, "markdown").blocks[1].content)
        table.insert(out, raw(string.format("\\srcfold{%d}{%d}{%s}", prev + 1, first - 1, gap)))
      end
      table.insert(out, raw(listing(b)))
      prev = tonumber(b.attributes["last-line"])
    elseif b.t == "Plain" and b.content[1] and b.content[1].t == "Image" then
      -- a drawn stanza: the TikZ file drawn.lua wrote
      table.insert(out, raw("\\par\\smallskip\\input{" .. b.content[1].src:gsub("%.tex$", "") .. "}\\par"))
    end
  end
  table.insert(out, raw("\\end{srcstanza}"))
  return out
end

local BOXES = { tldr = true, keyidea = true, think = true, answers = true }

local filter = {
  traverse = "topdown",

  Header = function(h)
    local out = {}
    if has_class(h, "appendix") and not in_appendix then
      in_appendix = true
      table.insert(out, raw("\\appendix"))
    end
    if h.attributes.number and h.level <= 3 then
      local counter = ({ "section", "subsection", "subsubsection" })[h.level]
      table.insert(out, set_counter(counter, h))
    end
    h.attributes.number = nil
    h.attributes.label = nil
    table.insert(out, h)
    return out
  end,

  Div = function(div)
    if has_class(div, "stanza") then
      return stanza(div), false
    end
    for name in pairs(BOXES) do
      if has_class(div, name) then
        local blocks = { raw("\\begin{" .. name .. "}") }
        blocks[#blocks + 1] = pandoc.Div(div.content)
        blocks[#blocks + 1] = raw("\\end{" .. name .. "}")
        return blocks
      end
    end
    if has_class(div, "pitfall") then
      local title = div.attributes.title
      local arg = title and ("[{" .. texinline.render(pandoc.read(title, "markdown").blocks[1].content) .. "}]") or ""
      return { raw("\\begin{pitfall}" .. arg), pandoc.Div(div.content), raw("\\end{pitfall}") }
    end
    if has_class(div, "proposition") then
      local title = div.attributes.title
      local arg = title and ("[{" .. texinline.render(pandoc.read(title, "markdown").blocks[1].content) .. "}]") or ""
      return {
        set_counter("proposition", div),
        raw("\\begin{proposition}" .. arg .. "\\label{" .. div.identifier .. "}"),
        pandoc.Div(div.content),
        raw("\\end{proposition}"),
      }
    end
    if has_class(div, "proof") then
      return { raw("\\begin{proof}"), pandoc.Div(div.content), raw("\\end{proof}") }
    end
  end,

  Table = function(t)
    if t.attributes.number then
      local before = set_counter("table", t)
      t.attributes.number = nil
      t.attributes.label = nil
      return { before, t }
    end
  end,

  Figure = function(f)
    local img = f.content[1] and f.content[1].content and f.content[1].content[1]
    if not (img and img.t == "Image" and img.src:match("%.tex$")) then
      fail("a figure must be a TikZ file under figures/: " .. f.identifier)
      return nil
    end
    return {
      set_counter("figure", f),
      raw(
        "\\begin{figure}[ht]\\centering\n\\input{"
          .. img.src:gsub("%.tex$", "")
          .. "}\n\\caption{"
          .. caption_tex(f.caption.long)
          .. "}\\label{"
          .. f.identifier
          .. "}\n\\end{figure}"
      ),
    }, false
  end,

  CodeBlock = function(b)
    return raw(listing(b))
  end,

  Span = texinline.filter.Span,
  Code = texinline.filter.Code,
}

function Pandoc(doc)
  doc = doc:walk(filter)
  if #errors > 0 then
    for _, e in ipairs(errors) do
      io.stderr:write("latex: ", e, "\n")
    end
    error(string.format("latex: %d problem(s)", #errors))
  end
  return doc
end
