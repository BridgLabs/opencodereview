### Fixed

- Stop reviews from failing with "Frozen evidence exceeds its approved budget" once the review
  archive storage fills up. Before, only merged pull requests freed their frozen code, so open and
  closed pull requests and every re-run kept adding archives until no review could start. Now a
  closed pull request frees its code, an open pull request keeps only its latest finished review's
  code, and storage is cleared as each review ends. A full store now says so plainly.
