-- anchors.lua: filter 1 of the kit's pipeline. Fills every anchored code block
-- from the repository, writes the line numbers of `.src-line` spans, checks
-- `.quote` spans and code that name a `file`, and checks the `tint-*` and
-- `frame` tokens of anchored blocks. Every broken anchor of the unit is
-- reported, then the run fails.
--
-- Metadata, set by the build with -M:
--   source-root  the directory the anchors' `file` paths are relative to
--   used-files   a path; the filter writes the quoted files there, one per line

package.path = pandoc.path.directory(PANDOC_SCRIPT_FILE) .. "/?.lua;" .. package.path
local anchor = require("anchor")
local stringify = pandoc.utils.stringify

local root
local errors = {}
local used = {}

local function fail(what)
  table.insert(errors, what)
end

local function use(file)
  used[file] = true
end

local function has_class(el, class)
  for _, c in ipairs(el.classes) do
    if c == class then
      return true
    end
  end
  return false
end

-- The mark tokens of a filled block, each found once in its text.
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

local function fill_block(block)
  local attr = block.attributes
  local file = attr.file
  if not file then
    return nil
  end
  if block.text ~= "" then
    fail(file .. ": an anchored code block must be empty in the source")
    return nil
  end
  use(file)
  local a, b = anchor.range(root, file, attr.start, attr["end"], attr.before)
  if not a then
    fail(b)
    return nil
  end
  block.text = anchor.text(root, file, a, b)
  attr["first-line"] = tostring(a)
  attr["last-line"] = tostring(b)
  check_tokens(block, file .. ":" .. anchor.show(a, b))
  return block
end

local function quote_in_file(file, text)
  use(file)
  local ok, err = anchor.contains(root, file, text)
  if ok == nil then
    fail(err)
  elseif not ok then
    fail(string.format("%s: does not contain the quoted %q", file, text))
  end
end

local filter = {
  CodeBlock = fill_block,

  -- A pipe table needs `\|` for a `|` in a cell, and pandoc keeps the
  -- backslash inside inline code; the code means the `|`.
  Table = function(t)
    return t:walk({
      Code = function(code)
        code.text = code.text:gsub("\\|", "|")
        return code
      end,
    })
  end,

  Span = function(span)
    local attr = span.attributes
    if has_class(span, "src-line") then
      if #span.content > 0 then
        fail("a src-line span must be empty: " .. stringify(span))
        return nil
      end
      use(attr.file)
      local a, b = anchor.range(root, attr.file, attr.start, attr["end"], attr.before)
      if not a then
        fail(b)
        return nil
      end
      span.content = { pandoc.Str(anchor.show(a, b)) }
      return span
    end
    if has_class(span, "quote") and attr.file then
      quote_in_file(attr.file, anchor.unsmart(span.content))
    end
  end,

  Code = function(code)
    if has_class(code, "quote") and code.attributes.file then
      quote_in_file(code.attributes.file, code.text)
    end
  end,
}

function Pandoc(doc)
  root = doc.meta["source-root"] and stringify(doc.meta["source-root"])
  if not root then
    error("anchors.lua: set -M source-root=<dir>")
  end
  doc = doc:walk(filter)

  local out = doc.meta["used-files"] and stringify(doc.meta["used-files"])
  if out then
    local names = {}
    for file in pairs(used) do
      table.insert(names, file)
    end
    table.sort(names)
    local fh = assert(io.open(out, "w"))
    fh:write(table.concat(names, "\n"), "\n")
    fh:close()
  end

  if #errors > 0 then
    table.sort(errors)
    for _, e in ipairs(errors) do
      io.stderr:write("anchor: ", e, "\n")
    end
    error(string.format("anchors: %d broken anchor(s)", #errors))
  end
  doc.meta["source-root"] = nil
  doc.meta["used-files"] = nil
  return doc
end
