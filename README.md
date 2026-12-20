# vpMobilScraper

A Rust command-line scraper for class timetables on
[Stundenplan24](https://www.stundenplan24.de/). It reads the portal's XML data
directly, selects the configured class, and prints the timetable as JSON. It
does not launch a browser.

The default school number is `10040832`, and the default class is `10e`.

## Requirements

- Rust 1.85 or newer (edition 2024)
- Internet access to Stundenplan24
- A valid Stundenplan24 username and password

## Install and configure

Clone this repository and open a terminal in its directory. Copy the example
environment file and enter your own account details:

```bash
cp .env.example .env
```

```dotenv
STUNDENPLAN_USERNAME=your_username
STUNDENPLAN_PASSWORD=your_password
STUNDENPLAN_KLASSE=10e
```

Keep `.env` private. It is excluded by `.gitignore`; never commit or share it.
If credentials are not set in `.env` or the process environment, the program
prompts for them (the password prompt is hidden).

## Run

Cargo downloads and builds the Rust dependencies on the first run:

```bash
cargo run --release
```

To use a different class, change `STUNDENPLAN_KLASSE` in `.env`. To use another
compatible Stundenplan24 mobile class-plan page, pass its URL:

```bash
cargo run --release -- --url https://www.stundenplan24.de/SCHOOL_NUMBER/mobil/plankl.html
```

## Date selection and performance

The scraper fetches the school's class list and a likely timetable XML in
parallel, without launching a browser. It then uses the school's free-day
calendar to confirm the correct date and fetches another plan only if needed.
The date follows the portal's default behavior: today before noon, tomorrow
from noon onward, skipping weekends and school-free days.

## Output

The timetable is printed as formatted JSON:

```json
{
  "url": "https://www.stundenplan24.de/10040832/mobil/plankl.html",
  "fetched_at": "2026-12-20T14:00:00+00:00",
  "plan": "Mo, 21.12.2026 - 10e",
  "aktualisiert": "(aktualisiert am 18.12.2026, 13:08)",
  "stunden": [
    {
      "stunde": "1.",
      "fach": "Subject",
      "lehrer": "Teacher",
      "raum": "Room",
      "info": ""
    }
  ]
}
```

Save it to a file if needed:

```bash
cargo run --release > timetable.json
```

Errors are written to standard error and return a non-zero exit code.

## Tests

Run the unit tests with:

```bash
cargo test
```

## Troubleshooting

- **HTTP 401:** Check that the username and password are correct and that the
  account can open the school's timetable in a browser.
- **Class not found:** Check `STUNDENPLAN_KLASSE` against the class list shown
  on the portal.
- **No timetable data for this date:** The portal may not have published that
  date's schedule yet.
- **Missing `.env` values:** Check the values in `.env`, or define the
  `STUNDENPLAN_USERNAME`, `STUNDENPLAN_PASSWORD`, and `STUNDENPLAN_KLASSE`
  environment variables. The `.env` file is loaded from the project directory,
  even when you start the program from elsewhere.

This project is not affiliated with or endorsed by Stundenplan24. Only access
timetables you are authorized to view, and follow the portal's terms of use.
