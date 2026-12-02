-- anchor.lua: the source-anchor rule of the kit (README.md, "Stanzas"), shared
-- by the Markdown filter (anchors.lua) and the figure preprocessor (figures.lua).
--
--   start          the one line that contains it; zero or several fail
--   end            the one line after start that contains it; zero or several fail
--   before         the one line after start that contains it ends the excerpt
--                  before it, without the blank lines in front of it
--   neither        `start` alone is one line; no `start` is the whole file
--
-- Every function returns nil and a message instead of raising, so the caller
-- can report every broken anchor of a unit in one run.

local M = {}

local cache = {}

-- The lines of `file` (relative to `root`), without their newlines.
function M.lines(root, file)
  local path = root .. "/" .. file
  if cache[path] then
    return cache[path]
  end
  local fh = io.open(path, "rb")
  if not fh then
    return nil, file .. ": not in the docs build's src (add it to the fileset that feeds lib.mkDocs)"
  end
  local text = fh:read("a")
  fh:close()
  local lines = {}
  for line in (text .. "\n"):gmatch("(.-)\n") do
    table.insert(lines, line)
  end
  -- A final newline ends the last line; it does not start an empty one.
  if text:sub(-1) == "\n" then
    table.remove(lines)
  end
  cache[path] = lines
  return lines
end

-- Indexes of the lines in [from, to] that contain `needle`, as plain text.
local function matches(lines, needle, from, to)
  local found = {}
  for i = from, to do
    if lines[i]:find(needle, 1, true) then
      table.insert(found, i)
    end
  end
  return found
end

local function one(found, what, needle, file)
  if #found ~= 1 then
    return nil, string.format("%s: %s %q matches %d lines%s", file, what, needle, #found,
      what == "start" and "" or " after start")
  end
  return found[1]
end

-- First and last line of an excerpt.
function M.range(root, file, start, end_, before)
  local lines, err = M.lines(root, file)
  if not lines then
    return nil, err
  end
  if end_ and before then
    return nil, file .. ": give `end` or `before`, not both"
  end
  if not start then
    if end_ or before then
      return nil, file .. ": `end` and `before` need a `start`"
    end
    return 1, #lines
  end
  local a, e1 = one(matches(lines, start, 1, #lines), "start", start, file)
  if not a then
    return nil, e1
  end
  if end_ then
    local b, e2 = one(matches(lines, end_, a + 1, #lines), "end", end_, file)
    if not b then
      return nil, e2
    end
    return a, b
  end
  if before then
    local b, e2 = one(matches(lines, before, a + 1, #lines), "before", before, file)
    if not b then
      return nil, e2
    end
    b = b - 1
    while b > a and lines[b]:match("^%s*$") do
      b = b - 1
    end
    return a, b
  end
  return a, a
end

-- The text of lines a..b.
function M.text(root, file, a, b)
  local lines = M.lines(root, file)
  return table.concat(lines, "\n", a, b)
end

-- "12" or "12–19".
function M.show(a, b, dash)
  if a == b then
    return tostring(a)
  end
  return tostring(a) .. (dash or "–") .. tostring(b)
end

-- Whether `file` contains `name` as a whole identifier (letters, digits, `_`,
-- `'` and `-` belong to an identifier).
function M.has_name(root, file, name)
  local lines, err = M.lines(root, file)
  if not lines then
    return nil, err
  end
  local text = table.concat(lines, "\n")
  local init = 1
  while true do
    local s, e = text:find(name, init, true)
    if not s then
      return false
    end
    local before = s > 1 and text:sub(s - 1, s - 1) or ""
    local after = text:sub(e + 1, e + 1)
    if not before:match("[%w_'%-]") and not after:match("[%w_'%-]") then
      return true
    end
    init = s + 1
  end
end

-- The text of a quote's inlines as the source wrote it: pandoc's smart
-- typography turns "x" into curly quotes, ' into an apostrophe, -- into an en
-- dash and ... into an ellipsis, none of which the quoted file contains.
function M.unsmart(inlines)
  local text = pandoc.utils.stringify(pandoc.Inlines(inlines):walk({
    Quoted = function(q)
      local mark = q.quotetype == "DoubleQuote" and '"' or "'"
      local out = pandoc.Inlines({ pandoc.Str(mark) })
      out:extend(q.content)
      out:insert(pandoc.Str(mark))
      return out
    end,
  }))
  return (text:gsub("\u{2019}", "'"):gsub("\u{2018}", "'"):gsub("\u{201C}", '"'):gsub("\u{201D}", '"')
    :gsub("\u{2014}", "---"):gsub("\u{2013}", "--"):gsub("\u{2026}", "..."))
end

-- Whether `file` contains `needle` as plain text.
function M.contains(root, file, needle)
  local lines, err = M.lines(root, file)
  if not lines then
    return nil, err
  end
  return table.concat(lines, "\n"):find(needle, 1, true) ~= nil
end

-- A mark token of `tint-*` or `frame`: the text without its «» must occur
-- once in `text`; the part between «» (or the whole token) is the mark.
function M.token(text, token)
  local plain = token:gsub("«", ""):gsub("»", "")
  local count, init, at = 0, 1, nil
  while true do
    local s = text:find(plain, init, true)
    if not s then
      break
    end
    count = count + 1
    at = at or s
    init = s + 1
  end
  if count ~= 1 then
    return nil, string.format("token %q occurs %d times in its block", token, count)
  end
  local lead, mark = token:match("^(.-)«(.-)»")
  if not mark then
    lead, mark = "", plain
  else
    lead = lead:gsub("«", ""):gsub("»", "")
  end
  return at + #lead, #mark
end

return M
