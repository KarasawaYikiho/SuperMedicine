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
  df <- read.table(path, header = TRUE, sep = sep, stringsAsFactors = FALSE,
                   check.names = FALSE, comment.char = "", na.strings = c("", "NA", "N/A", "null"))
  if (!nrow(df) || anyDuplicated(names(df)) || any(!nzchar(names(df)))) stop("invalid input table")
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
  if (length(out) == 0) stop("no numeric columns found for analysis")
  out
}

emit <- function(value, output) {
  text <- paste(capture.output(print(value)), collapse = "\n")
  if (!is.null(output) && output != "") {
    if (!is.null(input) && normalizePath(input) == normalizePath(output, mustWork = FALSE)) {
      stop("output would replace the input")
    }
    dir.create(dirname(output), showWarnings = FALSE, recursive = TRUE)
    writeLines(text, output)
  } else cat(text, "\n", sep = "")
}

descriptive <- function(cols) {
  lapply(lapply(cols, na.omit), function(x) list(count = length(x), mean = mean(x), sd = sd(x), min = min(x), median = median(x), max = max(x)))
}

missing_summary <- function(df) {
  lapply(df, function(x) list(missing = sum(is.na(x) | trimws(as.character(x)) == ""), missing_rate = mean(is.na(x) | trimws(as.character(x)) == "")))
}

scale_summary <- function(cols) {
  lapply(cols, function(x) list(z_score = if (diff(range(x, na.rm = TRUE)) == 0) x * 0 else as.numeric(scale(x)),
                                min_max = if (diff(range(x, na.rm = TRUE)) == 0) x * 0 else (x - min(x, na.rm = TRUE)) / diff(range(x, na.rm = TRUE))))
}

correlation_summary <- function(cols) {
  data <- na.omit(as.data.frame(cols))
  list(pearson = cor(data, method = "pearson"), spearman = cor(data, method = "spearman"))
}

linear_regression <- function(cols) {
  data <- na.omit(as.data.frame(head(cols, 2L)))
  if (ncol(data) < 2) stop("linear-regression requires at least two numeric columns")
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

kmeans_summary <- function(cols) {
  data <- na.omit(as.data.frame(cols))
  k <- min(2, nrow(data))
  set.seed(42)
  fit <- kmeans(data, centers = k, nstart = 5)
  list(centers = fit$centers, cluster = fit$cluster)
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
  x <- na.omit(cols[[1]])
  list(n = length(x), mean = mean(x), first_difference_mean = if (length(x) > 1) mean(diff(x)) else 0, lag1_autocorrelation = if (length(x) > 2) cor(x[-length(x)], x[-1]) else 0)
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
    return(chisq.test(table(df[[factors[1]]], df[[factors[2]]])))
  }
  group_col <- if (is.null(columns)) setdiff(colnames(df), names(cols))[1] else trimws(strsplit(columns, ",")[[1]])[2]
  if (is.na(group_col)) stop("anova requires a categorical group column")
  value_col <- names(cols)[1]
  summary(aov(df[[value_col]] ~ as.factor(df[[group_col]])))
}

run_action <- function(kind, df, cols) {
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
    "kmeans" = kmeans_summary(cols),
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

if ("--check-deps" %in% args) {
  cat("Baseline R data-analysis actions use base/recommended R packages; heavy ML wrappers are optional.\n")
  quit(status = 0)
}

tryCatch({
  if (length(args) %% 2L != 0L) stop("incomplete argument")
  flags <- if (length(args)) args[seq(1L, length(args), 2L)] else character()
  if (anyDuplicated(flags) || !all(flags %in% c("--input","--output","--tool-kind","--columns"))) {
    stop("unknown or duplicate option")
  }
  df <- read_rows(input)
  if (!is.null(columns)) {
    selected <- trimws(strsplit(columns, ",")[[1]])
    if (!length(selected) || grepl(",\\s*$", columns) || anyDuplicated(selected) ||
        !all(selected %in% names(df))) stop("unknown or duplicate column name")
    if (kind %in% c("linear-regression", "logistic-regression", "chi-square", "anova") &&
        length(selected) != 2L) stop("expected two column names")
  }
  cols <- if (kind %in% c("missing", "chi-square", "random-forest", "gradient-boosting")) {
    list()
  } else numeric_columns(df, columns)
  if (kind == "all-light") {
    kinds <- c("descriptive", "missing", "scale", "correlation", "linear-regression", "logistic-regression", "pca", "kmeans", "hierarchical-clustering", "time-series", "t-test", "chi-square", "anova")
    result <- lapply(kinds, function(k) tryCatch(run_action(k, df, cols), error = function(e) list(error = conditionMessage(e))))
    names(result) <- kinds
  } else {
    result <- run_action(kind, df, cols)
  }
  emit(list(status = "ok", demo = is.null(input), tool_kind = kind, result = result), output)
}, error = function(e) {
  cat(paste("ERROR:", conditionMessage(e), "\n"), file = stderr())
  quit(status = 2)
})
