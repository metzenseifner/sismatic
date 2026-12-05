-- figvalues.lua: the evidence part of the figure preprocessor. Run as
--   pandoc lua figvalues.lua <evidence.json> <in-dir> <out-dir> <ids-file>
-- It copies every <in-dir>/*.tex to <out-dir>, replacing \srcvalue{id} with
-- the value, and writes the ids it used to <ids-file> as `values:<id>` lines,
-- for evidence.lua's check that every value is used. An unknown id fails.

local evidence, indir, outdir, idsfile = arg[1], arg[2], arg[3], arg[4]
assert(evidence and indir and outdir and idsfile, "usage: figvalues.lua <json> <in> <out> <ids>")

local fh = assert(io.open(evidence))
local values = pandoc.json.decode(fh:read("a"), false).values
fh:close()

local used, errors = {}, {}
pandoc.system.make_directory(outdir, true)
for _, entry in ipairs(pandoc.system.list_directory(indir)) do
  if entry:match("%.tex$") then
    local inh = assert(io.open(indir .. "/" .. entry, "rb"))
    local text = inh:read("a")
    inh:close()
    text = text:gsub("\\srcvalue{([^}]*)}", function(id)
      if values[id] == nil then
        table.insert(errors, "figures/" .. entry .. ": value `" .. id .. "` is not in the evidence")
        return "??"
      end
      used[id] = true
      return values[id]
    end)
    local outh = assert(io.open(outdir .. "/" .. entry, "wb"))
    outh:write(text)
    outh:close()
  end
end

local ids = {}
for id in pairs(used) do
  table.insert(ids, "values:" .. id)
end
table.sort(ids)
local idh = assert(io.open(idsfile, "w"))
idh:write(table.concat(ids, "\n"), #ids > 0 and "\n" or "")
idh:close()

if #errors > 0 then
  for _, e in ipairs(errors) do
    io.stderr:write("evidence: ", e, "\n")
  end
  error(string.format("figvalues: %d unknown value(s)", #errors))
end
