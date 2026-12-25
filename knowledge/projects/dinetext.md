---
title: DineText
summary: An SMS marketing web app for restaurants. Customers sign up by scanning a QR code, and restaurants send personalised and scheduled text messages, with consent checks and unsubscribe built in.
tagline: Restaurants text their own customers, who join by scanning a QR code.
highlights:
  - value: "Live"
    label: "at dinetext.com"
  - value: "3 digits"
    label: "of a customer's phone number are all that staff can see"
  - value: "Every send"
    label: "checks consent again, so an unsubscribe always counts"
stack: [Python, Django, PostgreSQL, Gunicorn, WhiteNoise, AWS S3, Textbelt SMS API, Railway]
links:
  demo: https://dinetext.com
featured: false
status: Live at dinetext.com. The source code is private; the snapshots use demo data.
snapshots:
  - file: home.png
    alt: The DineText home page. The headline reads "Turn one-time guests into regulars with SMS", with buttons to create a restaurant account or sign in to the dashboard.
  - file: send-sms.png
    alt: The Send SMS page with demo data. A restaurant picks recipients and writes a message, with an option to schedule it; below, two scheduled messages personalised with each customer's name are pending.
  - file: subscribers.png
    alt: The Subscribers page with demo data. Six subscribers are listed with their sign-up times, and every phone number is masked except its last three digits.
---

## What it is

DineText is a Django web app that Nam built and deployed. It lets restaurants build an SMS list of their own customers and message them.

- **Restaurants** sign up, verify their account, and get a printable poster with a QR code for customer sign-up.
- **Customers** scan the code, sign up and verify, and can unsubscribe at any time.
- **From a dashboard**, restaurants send a message immediately, schedule a broadcast, or schedule a follow-up to one customer, with each message personalised. They can also see subscribers and a log of every message sent.

## How it is built

- Django 5.2 with views and URL modules split by feature, deployed on Railway with Gunicorn. PostgreSQL stores the data, WhiteNoise serves static files and optional S3 storage holds media.
- A separate worker process runs the scheduler for scheduled messages, including their retry state.
- Every outbound message goes through one SMS adapter, so logging and the opt-out footer stay consistent. Phone numbers are normalised before they are stored or sent.

## Engineering decisions worth asking about

- **Consent is checked when the message is sent,** not only when the customer signs up, so a customer who unsubscribes after a broadcast is scheduled doesn't receive it.
- **Phone numbers are masked in the dashboard.** Restaurant staff see only the last three digits of a subscriber's number.
- **One delivery path.** Immediate sends, broadcasts and single-customer follow-ups share the same messaging flow: recipient selection, personalisation, consent check, logging and retries.
