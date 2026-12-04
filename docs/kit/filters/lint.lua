-- lint.lua: the dialect lint and tintlint of the study-unit kit (README.md, "The lint").
-- A pandoc Lua filter that changes nothing: it walks the parsed unit, prints one
-- line per finding to stderr, and fails the pandoc run when there is any.
--
--   D  a class or attribute outside the dialect, or an undeclared role
--   U  untinted inline code containing a role word (not after the appendix heading)
--   L  a code block containing a role word, with neither .roles nor a tint-* attribute
--   R  raw LaTeX uses, when their number differs from the raw-latex entries

local stringify = pandoc.utils.stringify

local DIVS = {
  tldr = true, keyidea = true, think = true, pitfall = true, answers = true,
  proposition = true, proof = true, stanza = true, caption = true,
}
local DIV_ATTRS = { title = true }
local SPANS = { badge = true, cite = true, ["src-line"] = true, value = true }
local SPAN_ATTRS = { file = true, start = true, ["end"] = true, of = true }
local LANGS = { toml = true, nix = true, rust = true, console = true, out = true, text = true }
local BLOCK_ATTRS = { file = true, start = true, ["end"] = true, gap = true, evidence = true }
local HEADING_CLASSES = { appendix = true, unnumbered = true }

local roles = {} -- key -> true
local words = {} -- list of { word, key }
local findings = {}
local context = "(before the first heading)"
local in_appendix = false
local raw_uses = {}

local function find(code, what)
  table.insert(findings, string.format("%s [%s] %s", code, context, what))
end

local function is_word_char(c)
  return c ~= "" and c:match("[%w_]") ~= nil
end

-- The first role word in `text`, matched as a whole token: not preceded by a
-- word character or `$`, not followed by a word character (`-` separates).
local function role_word_in(text)
  for _, w in ipairs(words) do
    local init = 1
    while true do
      local s, e = text:find(w.word, init, true)
      if not s then break end
      local before = s > 1 and text:sub(s - 1, s - 1) or ""
      local after = text:sub(e + 1, e + 1)
      if not is_word_char(before) and before ~= "$" and not is_word_char(after) then
        return w
      end
      init = s + 1
    end
  end
  return nil
end

-- A class `role-<key>`: the key, after checking that it is declared.
local function role_of(class)
  local key = class:match("^role%-(.+)$")
  if key and not roles[key] then
    find("D", "role `" .. key .. "` is not declared in the front matter")
  end
  return key
end

-- Attribute names in sorted order, so findings come out in a stable order.
local function names_of(attributes)
  local names = {}
  for name, _ in pairs(attributes) do
    table.insert(names, name)
  end
  table.sort(names)
  return names
end

local function check_attrs(kind, attributes, allowed, prefix_ok)
  for _, name in ipairs(names_of(attributes)) do
    if not allowed[name] and not (prefix_ok and name:match(prefix_ok)) then
      find("D", kind .. " attribute `" .. name .. "` is not in the dialect")
    end
  end
end

local function read_roles(meta)
  local declared = {}
  for _, r in ipairs(meta.roles or {}) do
    local key = stringify(r.key or "")
    if key == "" then
      find("D", "a role in the front matter has no key")
    else
      roles[key] = true
      table.insert(declared, key)
      for _, w in ipairs(r.words or {}) do
        table.insert(words, { word = stringify(w), key = key })
      end
    end
  end
  -- Longer words first, so `dev-may-depend-on` is reported, not `may-depend-on`.
  table.sort(words, function(a, b)
    return #a.word > #b.word
  end)
end

local visitor = {
  Div = function(div)
    if div.classes[1] == "lint-root" then
      return
    end
    if #div.classes == 0 and div.identifier == "" then
      find("D", "a div with no class")
    end
    for _, c in ipairs(div.classes) do
      if not DIVS[c] and not role_of(c) then
        find("D", "div class `" .. c .. "` is not in the dialect")
      end
    end
    check_attrs("div", div.attributes, DIV_ATTRS)
  end,

  Span = function(span)
    for _, c in ipairs(span.classes) do
      if not SPANS[c] and not role_of(c) then
        find("D", "span class `" .. c .. "` is not in the dialect")
      end
    end
    check_attrs("span", span.attributes, SPAN_ATTRS)
  end,

  Code = function(code)
    local tinted = false
    for _, c in ipairs(code.classes) do
      if role_of(c) then
        tinted = true
      else
        find("D", "inline code class `" .. c .. "` is not in the dialect")
      end
    end
    check_attrs("inline code", code.attributes, {})
    if not tinted and not in_appendix then
      local w = role_word_in(code.text)
      if w then
        find("U", "untinted `" .. code.text .. "` names role word `" .. w.word .. "` (role " .. w.key .. ")")
      end
    end
  end,

  CodeBlock = function(block)
    local auto = false
    local tints = false
    for _, c in ipairs(block.classes) do
      if c == "roles" then
        auto = true
      elseif not LANGS[c] then
        find("D", "code block class `" .. c .. "` is not in the dialect")
      end
    end
    for _, name in ipairs(names_of(block.attributes)) do
      local key = name:match("^tint%-(.+)$")
      if key then
        tints = true
        if not roles[key] then
          find("D", "`" .. name .. "` names role `" .. key .. "`, which is not declared")
        end
      end
    end
    check_attrs("code block", block.attributes, BLOCK_ATTRS, "^tint%-")
    if not auto and not tints then
      local w = role_word_in(block.text)
      if w then
        find("L", "code block names role word `" .. w.word .. "` and has no tints")
      end
    end
  end,

  RawBlock = function(raw)
    table.insert(raw_uses, context .. ": block " .. raw.format)
  end,

  RawInline = function(raw)
    table.insert(raw_uses, context .. ": inline " .. raw.format .. " `" .. raw.text .. "`")
  end,
}

function Pandoc(doc)
  read_roles(doc.meta)
  for _, block in ipairs(doc.blocks) do
    if block.t == "Header" then
      context = stringify(block.content)
      for _, c in ipairs(block.classes) do
        if c == "appendix" then
          in_appendix = true
        elseif not HEADING_CLASSES[c] then
          find("D", "heading class `" .. c .. "` is not in the dialect")
        end
      end
    end
    -- Visit the block itself as well as everything inside it.
    pandoc.Div({ block }, pandoc.Attr("", { "lint-root" })):walk(visitor)
  end

  local listed = doc.meta["raw-latex"] or {}
  if #raw_uses ~= #listed then
    for _, use in ipairs(raw_uses) do
      table.insert(findings, "R " .. use)
    end
    table.insert(findings, string.format(
      "R %d raw uses, %d entries in raw-latex", #raw_uses, #listed))
  end

  for _, f in ipairs(findings) do
    io.stderr:write(f, "\n")
  end
  if #findings > 0 then
    error(string.format("lint: %d finding(s)", #findings))
  end
  return doc
end
