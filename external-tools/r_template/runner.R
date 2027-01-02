#!/usr/bin/env Rscript
# Standalone base R example. The host writes input and collects output in a fresh directory.
args <- commandArgs(trailingOnly = TRUE)
if (identical(args, "--check-deps")) {
  cat('{"status":"ok","packages":[]}\n')
  quit(status = 0)
}

read_table <- function(path) {
  if (is.null(path)) {
    return(data.frame(sample = c("A", "B", "C"), score = c("10", NA, "14")))
  }
  ext <- tolower(tools::file_ext(path))
  if (!ext %in% c("csv", "tsv")) stop("expected a CSV or TSV file")
  sep <- if (ext == "tsv") "\t" else ","
  widths <- count.fields(path, sep = sep, quote = "\"", comment.char = "")
  if (length(unique(widths[!is.na(widths)])) != 1L) stop("inconsistent column counts")
  table <- read.table(
    path, header = TRUE, sep = sep,
    quote = "\"", comment.char = "", check.names = FALSE, row.names = NULL,
    colClasses = "character", na.strings = character(), fileEncoding = "UTF-8-BOM",
    fill = FALSE, blank.lines.skip = TRUE
  )
  if (!nrow(table) || anyDuplicated(names(table)) || any(!nzchar(trimws(names(table))))) {
    stop("expected a rectangular table with unique column names")
  }
  table
}

tryCatch({
  if (length(args) %% 2L) stop("incomplete argument")
  keys <- if (length(args)) args[seq(1L, length(args), 2L)] else character()
  if (anyDuplicated(keys) || !all(keys %in% c("--input", "--output"))) stop("unknown or duplicate argument")
  value <- function(key) if (key %in% keys) args[2L * match(key, keys)] else NULL
  input <- value("--input")
  output <- value("--output")
  data <- read_table(input)
  missing <- vapply(data, function(x) {
    sum(is.na(x) | tolower(trimws(x)) %in% c("", "na", "n/a", "nan", "none", "null", "."))
  }, integer(1))
  lines <- c(
    sprintf("demo=%s", if (is.null(input)) "true" else "false"),
    sprintf("rows=%d", nrow(data)), sprintf("columns=%d", ncol(data)),
    sprintf("missing=%d", sum(missing)),
    "column\tmissing", paste(encodeString(names(data)), missing, sep = "\t")
  )
  if (is.null(output)) {
    cat(paste(lines, collapse = "\n"), "\n", sep = "")
  } else {
    if (tolower(tools::file_ext(output)) != "txt") stop("expected a TXT output")
    if (!is.null(input) && normalizePath(input) == normalizePath(output, mustWork = FALSE)) {
      stop("output would replace the input")
    }
    writeLines(enc2utf8(lines), output, useBytes = TRUE)
  }
}, error = function(e) {
  message(conditionMessage(e))
  quit(status = 2)
})
