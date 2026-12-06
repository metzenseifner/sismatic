-- figures.lua: the anchor part of the figure preprocessor. Run as
--   pandoc lua figures.lua <source-root> <in-dir> <out-dir> <used-files>
-- It copies every <in-dir>/*.tex to <out-dir>, replacing
--   \srcline{file}{start}            the line number
--   \srclines{file}{start}{end}      the range, as a--b
--   \srcname{file}{name}             name, checked to occur as an identifier
-- and leaves \srcvalue{id} for the evidence step. Every broken reference of
-- every figure is reported, then the run fails.

-- Run by `pandoc lua`, the script path is arg[0], not PANDOC_SCRIPT_FILE.
package.path = pandoc.path.directory(arg[0]) .. "/?.lua;" .. package.path
local anchor = require("anchor")

local root, indir, outdir, usedpath = arg[1], arg[2], arg[3], arg[4]
assert(root and indir and outdir and usedpath, "usage: figures.lua <root> <in> <out> <used-files>")

local errors, used = {}, {}

-- The n brace groups that start at s[i], or nil when the braces do not balance.
local function groups(s, i, n)
  local out = {}
  for _ = 1, n do
    if s:sub(i, i) ~= "{" then
      return nil
    end
    local depth, j = 0, i
    repeat
      local c = s:sub(j, j)
      if c == "{" then
        depth = depth + 1
      elseif c == "}" then
        depth = depth - 1
      elseif c == "" then
        return nil
      end
      j = j + 1
    until depth == 0
    table.insert(out, s:sub(i + 1, j - 2))
    i = j
  end
  return out, i
end

local ARITY = { srcline = 2, srclines = 3, srcname = 2 }

local function expand(name, args, where)
  local file = args[1]
  used[file] = true
  if name == "srcname" then
    local ok, err = anchor.has_name(root, file, args[2])
    if ok == nil then
      table.insert(errors, where .. ": " .. err)
    elseif not ok then
      table.insert(errors, string.format("%s: %s does not contain the name %q", where, file, args[2]))
    end
    return (args[2]:gsub("_", "\\_"))
  end
  local a, b = anchor.range(root, file, args[2], args[3], nil)
  if not a then
    table.insert(errors, where .. ": " .. b)
    return "??"
  end
  return anchor.show(a, b, "--")
end

local function process(text, where)
  local out, i = {}, 1
  while true do
    local s, e, name = text:find("\\(src%a+)", i)
    if not s then
      table.insert(out, text:sub(i))
      break
    end
    table.insert(out, text:sub(i, s - 1))
    local n = ARITY[name]
    -- Inside a TeX comment (an unescaped % earlier on the line) nothing expands.
    local line_start = s
    while line_start > 1 and text:sub(line_start - 1, line_start - 1) ~= "\n" do
      line_start = line_start - 1
    end
    local prefix = text:sub(line_start, s - 1)
    for k = 1, #prefix do
      if prefix:sub(k, k) == "%" and (k == 1 or prefix:sub(k - 1, k - 1) ~= "\\") then
        n = nil
        break
      end
    end
    if not n then
      -- \srcvalue and anything else: left for a later step
      table.insert(out, text:sub(s, e))
      i = e + 1
    else
      local args, next_i = groups(text, e + 1, n)
      if not args then
        table.insert(errors, string.format("%s: \\%s needs %d balanced brace groups", where, name, n))
        table.insert(out, text:sub(s, e))
        i = e + 1
      else
        table.insert(out, expand(name, args, where))
        i = next_i
      end
    end
  end
  return table.concat(out)
end

pandoc.system.make_directory(outdir, true)
for _, entry in ipairs(pandoc.system.list_directory(indir)) do
  if entry:match("%.tex$") then
    local fh = assert(io.open(indir .. "/" .. entry, "rb"))
    local text = fh:read("a")
    fh:close()
    local result = process(text, "figures/" .. entry)
    local oh = assert(io.open(outdir .. "/" .. entry, "wb"))
    oh:write(result)
    oh:close()
  end
end

local names = {}
for file in pairs(used) do
  table.insert(names, file)
end
table.sort(names)
local uh = assert(io.open(usedpath, "w"))
uh:write(table.concat(names, "\n"), #names > 0 and "\n" or "")
uh:close()

if #errors > 0 then
  table.sort(errors)
  for _, e in ipairs(errors) do
    io.stderr:write("anchor: ", e, "\n")
  end
  error(string.format("figures: %d broken reference(s)", #errors))
end
