-- site.lua: the site writer, a pandoc custom writer, run after drawn.lua:
--   pandoc -f json unit.json -t site.lua -o page.md
-- It writes the Markdown that MkDocs Material reads with the extensions of
-- mkdocs.yml (admonition, pymdownx.details, pymdownx.arithmatex, attr_list),
-- and raw HTML where that Markdown has no form:
--
--   boxes                    admonitions; answers collapsed (???)
--   headings                 the number from numbers.lua, then the text, {#id}
--   ::: stanza               <figure class="stanza">: the caption, then each code
--                            block as <pre><code> with its line numbers and its
--                            tints as <span>s, HTML-escaped, without syntax colors;
--                            a drawn stanza shows the SVG of its TikZ file
--   tables, figures          HTML with the numbered caption
--   role tokens              <code class="role tint-X">
--   math                     $...$ and $$...$$ for arithmatex
--
-- Labels ("Stanza 3") come from the `label` attributes numbers.lua set, so the
-- site shows the numbers the PDF shows.

package.path = pandoc.path.directory(PANDOC_SCRIPT_FILE) .. "/?.lua;" .. package.path
local anchor = require("anchor")
local stringify = pandoc.utils.stringify

local tints = {} -- role key -> palette color
local words = {} -- list of { word, key }

local function has_class(el, class)
  for _, c in ipairs(el.classes) do
    if c == class then
      return true
    end
  end
  return false
end

local function role_of(el)
  for _, c in ipairs(el.classes) do
    local key = c:match("^role%-(.+)$")
    if key then
      return key
    end
  end
end

local function esc(s)
  return (s:gsub("&", "&amp;"):gsub("<", "&lt;"):gsub(">", "&gt;"):gsub('"', "&quot;"))
end

local function role_html(text, key)
  return '<code class="role tint-' .. (tints[key] or "none") .. '">' .. esc(text) .. "</code>"
end

-- ---------------------------------------------------------------- inline HTML
-- For raw HTML blocks (stanza captions, tables, figures), where the Markdown
-- of the page is not read.

local html_inline_filter = {
  Span = function(span)
    local key = role_of(span)
    if key then
      local text = #span.content > 0 and stringify(span.content) or nil
      return pandoc.RawInline("html", role_html(text or key, key))
    end
    if has_class(span, "badge") then
      return pandoc.RawInline("html", '<span class="badge badge-' .. stringify(span.content) .. '">'
        .. stringify(span.content) .. "</span>")
    end
    if has_class(span, "cite") then
      return pandoc.RawInline("html", '<sup class="cite">' .. esc(stringify(span.content)) .. "</sup>")
    end
    return span.content
  end,
  Code = function(code)
    local key = role_of(code)
    if key then
      return pandoc.RawInline("html", role_html(code.text, key))
    end
    return pandoc.RawInline("html", "<code>" .. esc(code.text) .. "</code>")
  end,
  Math = function(m)
    if m.mathtype == "InlineMath" then
      return pandoc.RawInline("html", '<span class="arithmatex">\\(' .. esc(m.text) .. "\\)</span>")
    end
    return pandoc.RawInline("html", '<div class="arithmatex">\\[' .. esc(m.text) .. "\\]</div>")
  end,
}

local function html_inlines(inlines)
  local doc = pandoc.Pandoc({ pandoc.Plain(pandoc.Inlines(inlines)) }):walk(html_inline_filter)
  return (pandoc.write(doc, "html"):gsub("\n$", ""))
end

local function html_block(block)
  local doc = pandoc.Pandoc({ block }):walk(html_inline_filter)
  return (pandoc.write(doc, "html"))
end

local function caption_inlines(blocks)
  for _, b in ipairs(blocks or {}) do
    if b.content then
      return b.content
    end
  end
  return {}
end

-- ---------------------------------------------------------------- Markdown inlines

local inline

local function inlines(list)
  local out = {}
  for _, el in ipairs(list) do
    table.insert(out, inline(el))
  end
  return table.concat(out)
end

local function md_escape(s)
  s = s:gsub("\\", "\\\\"):gsub("([%*_%[%]`%$])", "\\%1"):gsub("&", "&amp;"):gsub("<", "&lt;")
  return s
end

local function code_span(text)
  local longest = 0
  for run in text:gmatch("`+") do
    longest = math.max(longest, #run)
  end
  local fence = string.rep("`", longest + 1)
  local pad = (text:match("^`") or text:match("`$")) and " " or ""
  return fence .. pad .. text .. pad .. fence
end

inline = function(el)
  local t = el.t
  if t == "Str" then
    return md_escape(el.text)
  elseif t == "Space" then
    return " "
  elseif t == "SoftBreak" then
    return " "
  elseif t == "LineBreak" then
    return "<br>"
  elseif t == "Emph" then
    return "*" .. inlines(el.content) .. "*"
  elseif t == "Strong" then
    return "**" .. inlines(el.content) .. "**"
  elseif t == "Code" then
    local key = role_of(el)
    if key then
      return role_html(el.text, key)
    end
    return code_span(el.text)
  elseif t == "Span" then
    local key = role_of(el)
    if key then
      return role_html(#el.content > 0 and stringify(el.content) or key, key)
    end
    if has_class(el, "badge") or has_class(el, "cite") then
      return html_inlines({ el })
    end
    return inlines(el.content)
  elseif t == "Link" then
    return "[" .. inlines(el.content) .. "](" .. el.target .. ")"
  elseif t == "Math" then
    if el.mathtype == "InlineMath" then
      return "$" .. el.text .. "$"
    end
    return "\n\n$$\n" .. el.text .. "\n$$\n\n"
  elseif t == "Quoted" then
    local open, close = "“", "”"
    if el.quotetype == "SingleQuote" then
      open, close = "‘", "’"
    end
    return open .. inlines(el.content) .. close
  elseif t == "RawInline" then
    return el.format == "html" and el.text or ""
  elseif t == "Image" then
    return "![" .. inlines(el.caption) .. "](" .. el.src:gsub("%.tex$", ".svg") .. ")"
  elseif t == "Superscript" then
    return "<sup>" .. inlines(el.content) .. "</sup>"
  elseif t == "Subscript" then
    return "<sub>" .. inlines(el.content) .. "</sub>"
  elseif t == "SmallCaps" or t == "Underline" or t == "Strikeout" then
    return inlines(el.content)
  elseif t == "Cite" then
    return inlines(el.content)
  elseif t == "Note" then
    error("site.lua: footnotes are not in the dialect")
  end
  error("site.lua: no rule for the inline " .. t)
end

-- ---------------------------------------------------------------- code

-- Each line of a code block as HTML: tints of `tint-*` and, with `.roles`,
-- of the role words.
local function code_lines(block)
  local text = block.text
  local marks = {} -- byte offset -> { len, key }
  for name, value in pairs(block.attributes) do
    local key = name:match("^tint%-(.+)$")
    if key then
      for token in (value .. "|"):gmatch("(.-)|") do
        local at, len = anchor.token(text, token)
        if at then
          marks[at] = { len = len, key = key }
        end
      end
    end
  end
  if has_class(block, "roles") then
    for _, w in ipairs(words) do
      local init = 1
      while true do
        local s, e = text:find(w.word, init, true)
        if not s then
          break
        end
        local before = s > 1 and text:sub(s - 1, s - 1) or ""
        local after = text:sub(e + 1, e + 1)
        if not before:match("[%w_$]") and not after:match("[%w_]") then
          local free = true
          for at, m in pairs(marks) do
            if s < at + m.len and at < e + 1 then
              free = false
            end
          end
          if free then
            marks[s] = { len = #w.word, key = w.key }
          end
        end
        init = e + 1
      end
    end
  end
  local out, i, line = {}, 1, {}
  local function flush()
    table.insert(out, table.concat(line))
    line = {}
  end
  while i <= #text do
    local m = marks[i]
    if m then
      local token = text:sub(i, i + m.len - 1)
      -- a token never spans lines (anchor.token found it on one)
      table.insert(line, '<span class="role tint-' .. (tints[m.key] or "none") .. '">' .. esc(token) .. "</span>")
      i = i + m.len
    else
      local c = text:sub(i, i)
      if c == "\n" then
        flush()
      else
        table.insert(line, esc(c))
      end
      i = i + 1
    end
  end
  flush()
  return out
end

local function pre(block)
  local first = tonumber(block.attributes["first-line"])
  local lines = code_lines(block)
  local out = {}
  for k, l in ipairs(lines) do
    if first then
      table.insert(out, '<span class="ln">' .. (first + k - 1) .. "</span>" .. l)
    else
      table.insert(out, l)
    end
  end
  return '<pre class="stanza-code' .. (first and " numbered" or "") .. '"><code>' .. table.concat(out, "\n")
    .. "</code></pre>"
end

local function stanza(div)
  local label = div.attributes.label or ""
  local caption
  for _, b in ipairs(div.content) do
    if b.t == "Div" and has_class(b, "caption") then
      caption = caption_inlines(b.content)
    end
  end
  local out = {
    '<figure class="stanza" id="' .. esc(div.identifier) .. '" markdown="0">',
    '<figcaption><span class="label">' .. esc(label) .. "</span> " .. html_inlines(caption or {}) .. "</figcaption>",
  }
  local prev
  for _, b in ipairs(div.content) do
    if b.t == "CodeBlock" then
      local first = tonumber(b.attributes["first-line"])
      if prev and b.attributes.gap and first then
        table.insert(out, '<div class="fold"><span class="ln">' .. (prev + 1) .. "–" .. (first - 1) .. "</span>⋮ "
          .. html_inlines(pandoc.read(b.attributes.gap, "markdown").blocks[1].content) .. "</div>")
      end
      table.insert(out, pre(b))
      prev = tonumber(b.attributes["last-line"])
    elseif b.t == "Plain" and b.content[1] and b.content[1].t == "Image" then
      local src = b.content[1].src:gsub("%.tex$", ".svg")
      table.insert(out, '<img class="drawn" src="' .. esc(src) .. '" alt="' .. esc(label) .. '">')
    end
  end
  table.insert(out, "</figure>")
  return table.concat(out, "\n")
end

-- ---------------------------------------------------------------- blocks

local block

local function blocks(list, sep)
  local out = {}
  for _, b in ipairs(list) do
    local s = block(b)
    if s ~= "" then
      table.insert(out, s)
    end
  end
  return table.concat(out, sep or "\n\n")
end

local function indent(s, by)
  local pad = string.rep(" ", by)
  return (pad .. s:gsub("\n", "\n" .. pad)):gsub("\n%s+\n", "\n\n"):gsub("%s+$", "")
end

local BOXES = {
  tldr = { "!!!", "abstract", "TLDR (too long; did not read)" },
  keyidea = { "!!!", "tip", "Key idea" },
  think = { "!!!", "info", "How to think" },
  pitfall = { "!!!", "warning", "Pitfall" },
  answers = { "???", "success", "Answers" },
  proof = { "!!!", "quote", "Proof" },
}

local function title_md(s)
  return pandoc.read(s, "markdown").blocks[1] and inlines(pandoc.read(s, "markdown").blocks[1].content) or ""
end

local function box(kind, div)
  local spec, title
  if kind == "proposition" then
    spec = { "!!!", "note" }
    title = div.attributes.label .. (div.attributes.title and (": " .. title_md(div.attributes.title)) or "")
  else
    spec = BOXES[kind]
    title = div.attributes.title and title_md(div.attributes.title) or spec[3]
  end
  local prefix = ""
  if div.identifier ~= "" then
    prefix = '<a id="' .. esc(div.identifier) .. '"></a>\n\n'
  end
  return prefix .. spec[1] .. " " .. spec[2] .. ' "' .. title:gsub('"', "&quot;") .. '"\n\n' .. indent(blocks(div.content), 4)
end

block = function(b)
  local t = b.t
  if t == "Para" or t == "Plain" then
    return inlines(b.content)
  elseif t == "Header" then
    local number = b.attributes.number
    local text = inlines(b.content)
    local attrs = b.identifier ~= "" and (" {#" .. b.identifier .. "}") or ""
    -- One level down: the page title is the page's only h1.
    return string.rep("#", math.min(b.level + 1, 6)) .. " " .. (number and (number .. " ") or "") .. text .. attrs
  elseif t == "BulletList" or t == "OrderedList" then
    local out = {}
    for k, item in ipairs(b.content) do
      local marker = t == "BulletList" and "- " or (tostring(k) .. ". ")
      local body = blocks(item, "\n\n")
      table.insert(out, marker .. indent(body, 4):sub(5))
    end
    return table.concat(out, "\n")
  elseif t == "CodeBlock" then
    local lang = b.classes[1] or "text"
    if lang == "out" then
      lang = "text"
    end
    return "```" .. lang .. "\n" .. b.text .. "\n```"
  elseif t == "Div" then
    if has_class(b, "stanza") then
      return stanza(b)
    end
    for kind in pairs(BOXES) do
      if has_class(b, kind) then
        return box(kind, b)
      end
    end
    if has_class(b, "proposition") then
      return box("proposition", b)
    end
    return blocks(b.content)
  elseif t == "Table" then
    local label = b.attributes.label
    if label then
      local long = b.caption.long
      if long[1] and long[1].content then
        long[1].content:insert(1, pandoc.Space())
        long[1].content:insert(1, pandoc.RawInline("html", '<span class="label">' .. esc(label) .. "</span>"))
      end
    end
    b.attributes.number = nil
    b.attributes.label = nil
    return html_block(b)
  elseif t == "Figure" then
    local img = b.content[1].content[1]
    return '<figure class="figure" id="' .. esc(b.identifier) .. '" markdown="0">\n<img src="'
      .. esc(img.src:gsub("%.tex$", ".svg")) .. '" alt="' .. esc(b.attributes.label or "") .. '">\n'
      .. '<figcaption><span class="label">' .. esc(b.attributes.label or "") .. "</span> "
      .. html_inlines(caption_inlines(b.caption.long)) .. "</figcaption>\n</figure>"
  elseif t == "BlockQuote" then
    return "> " .. blocks(b.content):gsub("\n", "\n> ")
  elseif t == "HorizontalRule" then
    return "---"
  elseif t == "RawBlock" then
    return b.format == "html" and b.text or ""
  end
  error("site.lua: no rule for the block " .. t)
end

function Writer(doc, opts)
  for _, r in ipairs(doc.meta.roles or {}) do
    local key = stringify(r.key)
    tints[key] = stringify(r.tint)
    for _, w in ipairs(r.words or {}) do
      table.insert(words, { word = stringify(w), key = key })
    end
  end
  table.sort(words, function(a, b)
    return #a.word > #b.word
  end)
  local head = {}
  table.insert(head, "# " .. inlines(doc.meta.title or {}))
  if doc.meta.subtitle then
    table.insert(head, "*" .. inlines(doc.meta.subtitle) .. "*")
  end
  if doc.meta.provenance then
    table.insert(head, "Study unit · " .. md_escape(stringify(doc.meta.provenance)))
  end
  -- -M pdf=<file>: the PDF of the same unit, next to the page.
  if doc.meta.pdf then
    table.insert(head, "[Download this guide as a PDF](" .. stringify(doc.meta.pdf) .. ")")
  end
  return table.concat(head, "\n\n") .. "\n\n" .. blocks(doc.blocks) .. "\n"
end
