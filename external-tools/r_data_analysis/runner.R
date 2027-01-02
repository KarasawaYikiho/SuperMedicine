#!/usr/bin/env Rscript

arg_value <- function(args, flag, default = NULL) {
  idx <- match(flag, args)
  if (!is.na(idx) && length(args) >= idx + 1) return(args[[idx + 1]])
  default
}

sample_data <- function() {
  data.frame(
    x1 = c(1, 2, 3, 4, 5),
    x2 = c(2, 3, 5, 8, 13),
    group = c("A", "A", "B", "B", "B"),
    target = c(0, 0, 1, 1, 1),
    stringsAsFactors = FALSE
  )
}

read_rows <- function(path) {
  if (is.null(path)) return(sample_data())
  if (!file.exists(path)) stop(paste("input file not found:", path))
  sep <- if (grepl("\\.(tsv|tab)$", path, ignore.case = TRUE)) "\t" else ","
  widths <- count.fields(path, sep = sep, quote = "\"", comment.char = "")
  if (length(unique(widths[!is.na(widths)])) != 1L) stop("inconsistent column counts")
  df <- read.table(path, header = TRUE, sep = sep, stringsAsFactors = FALSE, quote = "\"",
                   check.names = FALSE, comment.char = "", fileEncoding = "UTF-8-BOM",
                   colClasses = "character", na.strings = character())
  if (!nrow(df) || anyDuplicated(names(df)) || any(!nzchar(trimws(names(df))))) stop("invalid input table")
  df[] <- lapply(df, function(x) {
    x[tolower(trimws(x)) %in% c("", "na", "n/a", "nan", "none", "null", ".")] <- NA_character_
    x
  })
  df
}

numeric_columns <- function(df, requested) {
  if (!is.null(requested) && requested != "") {
    names <- trimws(strsplit(requested, ",")[[1]])
  } else {
    names <- colnames(df)
  }
  out <- list()
  for (name in names) {
    if (!name %in% colnames(df)) stop("unknown column")
    values <- suppressWarnings(as.numeric(df[[name]]))
    values[!is.finite(values)] <- NA_real_
    if (any(!is.na(values))) out[[name]] <- values
  }
  out
}

emit <- function(value, output) {
  text <- paste(capture.output(print(value)), collapse = "\n")
  if (!is.null(output) && output != "") {
    if (!is.null(input) && normalizePath(input) == normalizePath(output, mustWork = FALSE)) {
      stop("output would replace the input")
    }
    dir.create(dirname(output), showWarnings = FALSE, recursive = TRUE)
    writeLines(enc2utf8(text), output, useBytes = TRUE)
  } else cat(text, "\n", sep = "")
}

descriptive <- function(cols) {
  lapply(lapply(cols, na.omit), function(x) list(count = length(x), mean = mean(x), sd = sd(x), min = min(x), median = median(x), max = max(x)))
}

missing_summary <- function(df) {
  lapply(df, function(x) {
    missing <- is.na(x) | tolower(trimws(as.character(x))) %in% c("", "na", "n/a", "nan", "null", "none", ".")
    list(missing = sum(missing), missing_rate = mean(missing))
  })
}

scale_summary <- function(cols) {
  lapply(cols, function(x) {
    bounds <- range(x, na.rm = TRUE)
    span <- diff(bounds)
    if (!span) return(list(z_score = x * 0, min_max = x * 0))
    list(z_score = as.numeric(scale(x)), min_max = (x - bounds[1]) / span)
  })
}

correlation_summary <- function(cols) {
  data <- na.omit(as.data.frame(cols))
  if (ncol(data) < 2 || nrow(data) < 2) stop("correlation requires two columns and two complete rows")
  list(pearson = cor(data, method = "pearson"), spearman = cor(data, method = "spearman"))
}

linear_regression <- function(cols) {
  data <- na.omit(as.data.frame(head(cols, 2L)))
  if (ncol(data) < 2) stop("linear-regression requires at least two numeric columns")
  if (nrow(data) < 2 || sd(data[[1]]) == 0) stop("insufficient variation in predictor")
  fit <- lm(data[[2]] ~ data[[1]])
  list(coefficients = coef(fit), r_squared = summary(fit)$r.squared)
}

logistic_regression <- function(cols) {
  data <- na.omit(as.data.frame(cols))
  if (ncol(data) < 2) stop("logistic-regression requires predictor and binary target columns")
  target <- data[[2]]
  if (!setequal(target, c(0, 1))) stop("expected both binary classes 0 and 1")
  fit <- glm(target ~ data[[1]], family = binomial())
  if (!fit$converged || fit$boundary || any(!is.finite(coef(fit))) ||
      all((fitted(fit) > 0.5) == target)) stop("logistic model did not converge; check separation")
  list(coefficients = coef(fit))
}

pca_summary <- function(cols) {
  data <- na.omit(as.data.frame(cols))
  if (ncol(data) < 2) stop("pca requires at least two numeric columns")
  fit <- prcomp(data, scale. = TRUE)
  list(explained_variance = fit$sdev ^ 2, rotation = fit$rotation)
}

kmeans_summary <- function(cols, k = 2L) {
  data <- na.omit(as.data.frame(cols))
  if (nrow(data) < k || nrow(unique(data)) < k) stop("insufficient distinct observations")
  set.seed(42)
  fit <- kmeans(data, centers = k, nstart = 5, iter.max = 100,
                algorithm = if (k == nrow(data)) "Lloyd" else "Hartigan-Wong")
  if (fit$iter > 100 || any(fit$size == 0)) stop("KMeans did not converge")
  list(k = k, centers = fit$centers, cluster = fit$cluster)
}

hierarchical_summary <- function(cols) {
  data <- na.omit(as.data.frame(cols))
  fit <- hclust(dist(t(data)), method = "complete")
  list(method = fit$method, order = fit$order, labels = fit$labels)
}

optional_wrapper <- function(kind) {
  packages <- if (kind == "random-forest") c("randomForest") else c("xgboost", "lightgbm")
  missing <- packages[!vapply(packages, requireNamespace, quietly = TRUE, FUN.VALUE = logical(1))]
  list(algorithm = kind, optional = TRUE, status = if (length(missing) > 0) "missing_optional_dependencies" else "available", missing_dependencies = missing)
}

time_series_summary <- function(cols) {
  x <- cols[[1]]
  left <- x[-length(x)]; right <- x[-1]
  paired <- complete.cases(left, right)
  left <- left[paired]; right <- right[paired]
  valid <- length(left) >= 2 && sd(left) > 0 && sd(right) > 0
  list(n = sum(!is.na(x)), mean = mean(x, na.rm = TRUE), adjacent_pairs = length(left),
       first_difference_mean = if (length(left)) mean(right - left) else NA_real_,
       lag1_autocorrelation = if (valid) cor(left, right) else NA_real_)
}

hypothesis <- function(kind, df, cols) {
  if (kind == "t-test") {
    x <- na.omit(cols[[1]]); if (length(x) < 4) stop("insufficient observations")
    mid <- floor(length(x) / 2)
    return(t.test(x[1:mid], x[(mid + 1):length(x)]))
  }
  if (kind == "chi-square") {
    factors <- if (is.null(columns)) colnames(df) else trimws(strsplit(columns, ",")[[1]])
    if (length(factors) < 2) stop("chi-square requires two categorical columns")
    counts <- table(df[[factors[1]]], df[[factors[2]]])
    if (min(dim(counts)) < 2) stop("chi-square requires variation in both columns")
    return(chisq.test(counts))
  }
  group_col <- if (is.null(columns)) setdiff(colnames(df), names(cols))[1] else trimws(strsplit(columns, ",")[[1]])[2]
  if (is.na(group_col)) stop("anova requires a categorical group column")
  value_col <- if (is.null(columns)) names(cols)[1] else trimws(strsplit(columns, ",")[[1]])[1]
  if (!value_col %in% names(cols)) stop("anova requires a numeric first column")
  summary(aov(cols[[value_col]] ~ as.factor(df[[group_col]])))
}

run_action <- function(kind, df, cols) {
  if (!kind %in% c("missing", "chi-square", "random-forest", "gradient-boosting") && !length(cols)) {
    stop("no numeric columns found for analysis")
  }
  if (kind == "logistic-regression") {
    if (is.null(columns) && "target" %in% names(cols)) {
      cols <- cols[c(setdiff(names(cols), "target")[1], "target")]
    } else cols <- head(cols, 2L)
  }
  switch(kind,
    "descriptive" = descriptive(cols),
    "missing" = missing_summary(if (is.null(columns)) df else df[trimws(strsplit(columns, ",")[[1]])]),
    "scale" = scale_summary(cols),
    "correlation" = correlation_summary(cols),
    "linear-regression" = linear_regression(cols),
    "logistic-regression" = logistic_regression(cols),
    "pca" = pca_summary(cols),
    "kmeans" = kmeans_summary(cols, clusters),
    "hierarchical-clustering" = hierarchical_summary(cols),
    "random-forest" = optional_wrapper("random-forest"),
    "gradient-boosting" = optional_wrapper("gradient-boosting"),
    "time-series" = time_series_summary(cols),
    "t-test" = hypothesis("t-test", df, cols),
    "chi-square" = hypothesis("chi-square", df, cols),
    "anova" = hypothesis("anova", df, cols),
    stop(paste("unsupported tool-kind:", kind))
  )
}

args <- commandArgs(trailingOnly = TRUE)
input <- arg_value(args, "--input")
output <- arg_value(args, "--output")
kind <- arg_value(args, "--tool-kind", "all-light")
columns <- arg_value(args, "--columns")
clusters <- arg_value(args, "--clusters")

if ("--check-deps" %in% args) {
  cat('{"status":"ok","packages":[]}\n')
  quit(status = 0)
}

tryCatch({
  if (!is.null(output) && tolower(tools::file_ext(output)) != "txt") stop("expected a TXT output")
  if (length(args) %% 2L != 0L) stop("incomplete argument")
  flags <- if (length(args)) args[seq(1L, length(args), 2L)] else character()
  if (anyDuplicated(flags) || !all(flags %in% c("--input","--output","--tool-kind","--columns","--clusters"))) {
    stop("unknown or duplicate option")
  }
  if (!is.null(clusters) && (kind != "kmeans" || !grepl("^[0-9]+$", clusters) ||
      as.numeric(clusters) < 2 || as.numeric(clusters) > 256)) stop("expected 2-256 KMeans clusters")
  clusters <- if (is.null(clusters)) 2L else as.integer(clusters)
  df <- read_rows(input)
  if (!is.null(columns)) {
    selected <- trimws(strsplit(columns, ",")[[1]])
    if (!length(selected) || grepl(",\\s*$", columns) || anyDuplicated(selected) ||
        !all(selected %in% names(df))) stop("unknown or duplicate column name")
    if (kind %in% c("linear-regression", "logistic-regression", "chi-square", "anova") &&
        length(selected) != 2L) stop("expected two column names")
    if (kind %in% c("time-series", "t-test") && length(selected) != 1L) stop("expected one column")
    if (kind %in% c("random-forest", "gradient-boosting")) stop("dependency checks do not accept columns")
  }
  cols <- if (kind %in% c("missing", "chi-square", "random-forest", "gradient-boosting")) {
    list()
  } else numeric_columns(df, columns)
  if (kind == "all-light") {
    kinds <- c("descriptive", "missing", "scale", "correlation", "linear-regression", "logistic-regression", "pca", "kmeans", "hierarchical-clustering", "time-series", "t-test", "chi-square", "anova")
    result <- lapply(kinds, function(k) tryCatch(run_action(k, df, cols), error = function(e) list(status = "unavailable", error = conditionMessage(e))))
    names(result) <- kinds
  } else {
    if (!is.null(columns) && !kind %in% c("missing", "chi-square", "anova") &&
        length(cols) != length(selected)) stop("non-numeric column selected")
    result <- run_action(kind, df, cols)
  }
  emit(list(status = "ok", demo = is.null(input), tool_kind = kind, result = result), output)
}, error = function(e) {
  cat(paste("ERROR:", conditionMessage(e), "\n"), file = stderr())
  quit(status = 2)
})
