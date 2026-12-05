-- texinline.lua: the inline part of the dialect in LaTeX, shared by the
-- drawn stage (drawn.lua) and the LaTeX writer (latex.lua).
--
--   [text]{.role-x}, `code`{.role-x}   \rl{text}{x}: the tinted monospace token
--   []{.role-x}                        \role{x}: the role's own token
--   [N]{.badge}                        \bN (also F, A)
--   [282]{.cite}                       \cites{282}
--   .value, .quote, .src-line spans    their text (the filters have filled them)

local M = {}

local SPECIAL = {
  ["\\"] = "\\textbackslash{}",
  ["{"] = "\\{",
  ["}"] = "\\}",
  ["$"] = "\\$",
  ["&"] = "\\&",
  ["#"] = "\\#",
  ["^"] = "\\textasciicircum{}",
  ["_"] = "\\_",
  ["%"] = "\\%",
  ["~"] = "\\textasciitilde{}",
  ["`"] = "\\textasciigrave{}",
  ["'"] = "\\textquotesingle{}",
  ["-"] = "-{}",
  ["<"] = "\\textless{}",
  [">"] = "\\textgreater{}",
  [" "] = "\\ ",
}

-- TeX for a run of monospace text: specials escaped, every space kept.
function M.tt(s)
  return (s:gsub("[\\{}$&#^_%%~`'%- <>]", SPECIAL))
end

-- \texttt that may break after / . _ : - [ ( = so a long path or crate name in a
-- narrow table column or at the end of a line does not run into the margin.
function M.breakable_tt(s)
  local marked = s:gsub("([/%._:%-%[%(=])", "%1\1")
  local escaped = M.tt(marked):gsub("\1", "\\allowbreak{}")
  return "\\texttt{" .. escaped .. "}"
end

local function role_of(el)
  for _, c in ipairs(el.classes) do
    local key = c:match("^role%-(.+)$")
    if key then
      return key
    end
  end
end

local function has_class(el, class)
  for _, c in ipairs(el.classes) do
    if c == class then
      return true
    end
  end
  return false
end

M.filter = {
  Span = function(span)
    local key = role_of(span)
    if key then
      if #span.content == 0 then
        return pandoc.RawInline("latex", "\\role{" .. key .. "}")
      end
      return pandoc.RawInline("latex", "\\rl{" .. M.tt(pandoc.utils.stringify(span.content)) .. "}{" .. key .. "}")
    end
    if has_class(span, "badge") then
      return pandoc.RawInline("latex", "\\b" .. pandoc.utils.stringify(span.content))
    end
    if has_class(span, "cite") then
      return pandoc.RawInline("latex", "\\cites{" .. pandoc.utils.stringify(span.content) .. "}")
    end
    return span.content
  end,
  Code = function(code)
    local key = role_of(code)
    if key then
      return pandoc.RawInline("latex", "\\rl{" .. M.tt(code.text) .. "}{" .. key .. "}")
    end
    return pandoc.RawInline("latex", M.breakable_tt(code.text))
  end,
}

-- LaTeX for a list of inlines, with the dialect's inlines mapped.
function M.render(inlines)
  local doc = pandoc.Pandoc({ pandoc.Plain(pandoc.Inlines(inlines)) }):walk(M.filter)
  return (pandoc.write(doc, "latex"):gsub("\n$", ""))
end

return M
