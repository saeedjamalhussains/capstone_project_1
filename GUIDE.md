# TSBTChain User Guide

This guide uses the rules of ASD-STE100 Simplified Technical English. The sentences are short.
Each step has one action. Some technical names do not follow the STE dictionary.

## Contents

1. [Terms](#1-terms)
2. [Safety notices](#2-safety-notices)
3. [Start and stop the station](#3-start-and-stop-the-station)
4. [Log in to the admin panel](#4-log-in-to-the-admin-panel)
5. [Prepare the voter list](#5-prepare-the-voter-list)
6. [Create an election](#6-create-an-election)
7. [Start the voting](#7-start-the-voting)
8. [Cast a vote (voter procedure)](#8-cast-a-vote-voter-procedure)
9. [Check a vote with a receipt](#9-check-a-vote-with-a-receipt)
10. [Monitor the election](#10-monitor-the-election)
11. [Test the checking computers](#11-test-the-checking-computers)
12. [End the voting](#12-end-the-voting)
13. [Declare the result](#13-declare-the-result)
14. [Delete an election](#14-delete-an-election)
15. [Troubleshooting](#15-troubleshooting)
16. [Remove all election data](#16-remove-all-election-data)

---

## 1. Terms

| Term | Meaning |
|------|---------|
| Station | The computer that runs TSBTChain. One station can hold many elections. |
| Admin panel | The web page for election staff: `/admin`. |
| Voter booth | The web page for voters: `/`. |
| Voter list | The list of persons who can vote in one election. It is a CSV file. |
| Voting code | A 7-digit number. The voter uses it one time to cast a vote. It is a Time-Bound Soulbound Token (TSBT). |
| Receipt | A 64-character number. The voter gets it after the vote. It shows that the vote is on the chain. |
| Block | A group of encrypted votes on the blockchain. |
| Checking computer | One of the four PBFT validator nodes. In the code, it is a "node". |
| Quorum | The minimum number of checking computers that must agree. The quorum is 3 of 4. |

## 2. Safety notices

> **WARNING:** The admin username is `admin`. The admin password is `admin1234`. These values
> are fixed in `gateway/internal/auth/auth.go`. Change the password before a real election.
> If you do not change it, unauthorized persons can control the elections.

> **WARNING:** Do not connect the station to a public network. The station uses HTTP, not HTTPS.

> **CAUTION:** Do not delete or edit the files in the `data` folder while the station runs.
> If you do, the station can stop at the next start. The station checks all data at start.

> **NOTE:** The system never shows the number of votes for each candidate. It shows only the
> winner and the number of votes by which the winner won.

## 3. Start and stop the station

### 3.1 Start the station

1. Open a terminal in the root folder of the project.
2. If this is the first start, install the frontend packages:

   ```bash
   make setup
   ```

3. Start the station:

   ```bash
   make run
   ```

4. Make sure that the terminal shows this line:
   `Voter panel: http://127.0.0.1:8080/   Admin panel: http://127.0.0.1:8080/admin`

> **NOTE:** At each start, the station checks all blocks and all PBFT certificates.
> If one check fails, the station does not start.

### 3.2 Stop the station

1. Go to the terminal that runs the station.
2. Push `Ctrl` + `C`.

## 4. Log in to the admin panel

1. Open <http://127.0.0.1:8080/admin>.
2. In the **Username** field, type `admin`.
3. In the **Password** field, type `admin1234`.
4. Click **Log in**.
5. Make sure that the **All elections** page opens.

> **NOTE:** The panel keeps the login only in the open page. If you reload the page, you must log in again.

To log out, click **Log out**.

## 5. Prepare the voter list

The voter list is a CSV file. It has two columns.

1. Write this header on the first line: `voter_id,voter_name`
2. Write one voter on each subsequent line.
3. For each voter, write the voter ID, a comma, and the full name.

Rules for the voter list:

- The voter ID can have letters, digits, `-` and `_`. The maximum length is 64 characters.
- Each voter ID must be different.
- The maximum length of a name is 128 characters.
- The system does not look at upper case or lower case in the voter ID or the name.
- The system ignores extra spaces in the name.
- The maximum size of the file is 5 MB.

> **NOTE:** The station does not keep the names. It keeps only a hash of each name.

## 6. Create an election

1. In the admin panel, click **New election**.
2. In the **Election name** field, type the name. Use 1 to 120 characters.
3. In the **Candidates** field, type one candidate on each line.
   - Type 2 to 64 candidates.
   - Each name must be different. Use 1 to 64 characters for each name.
4. Add the voter list. Do one of these steps:
   - Click the file field and select the CSV file.
   - Paste the CSV text into the large text field.
5. Optional: set **Start voting at**. The station then starts the voting at this time.
6. Optional: set **End voting at**. This time must be in the future and after the start time.
7. Click **Create election**.
8. Make sure that the election page opens with the status **Draft** or **Scheduled**.

> **NOTE:** After you create the election, you cannot change its name or its candidates.
> You can change the voter list and the times until the voting starts.

### 6.1 Replace the voter list

You can do this procedure only before the voting starts.

1. Open the election. Go to the **Summary** tab.
2. In **Replace voter list**, select a new CSV file or paste the new text.
3. Click **Upload new voter list**.
4. Make sure that the message shows the new number of persons.

### 6.2 Change the times

1. Open the election. Go to the **Summary** tab.
2. In **Schedule**, set the new times.
3. Click **Save times**.

To remove the times, click **Clear times**.

> **NOTE:** After the voting starts, you can change only the end time.

## 7. Start the voting

If you set a start time, the station starts the voting at that time. To start the voting manually:

1. Open the election.
2. Click **Start voting now**.
3. Read the message. Click **Start voting**.
4. Make sure that the status changes to **Voting open**.

> **CAUTION:** After the voting starts, you cannot change the voter list or delete the election.

## 8. Cast a vote (voter procedure)

Give these steps to each voter.

1. Open <http://127.0.0.1:8080/>.
2. Find the election. Click **Vote in this election**.
3. Type your voter ID and your full name. Use the same values as on the voter list.
4. Click **Check my details**.
5. Read your 7-digit voting code. Remember it.
6. Click **I remember it — next**.
7. Type the 7-digit voting code.
8. Select one candidate.
9. Click **Submit my vote**.
10. Write down the receipt number. You need it to check your vote later.
11. Click **Finish**.

> **CAUTION:** The voting code stays valid for 120 seconds (the default time). The page shows the
> time that remains. If the time ends, do the procedure again from step 3.

> **NOTE:** The voting code does not show on the vote screen. This is intentional. The voter must
> type the code from memory.

> **NOTE:** Each voter can vote one time only in each election. A second attempt shows
> "you have already voted".

## 9. Check a vote with a receipt

Any person can do this procedure.

1. Open <http://127.0.0.1:8080/>.
2. Go to **Check a vote with its receipt number**.
3. Paste the receipt number.
4. Click **Check**.
5. Read the result:

| Result | Meaning |
|--------|---------|
| Green: "safely stored on the blockchain (block N)" | The vote is in block N. |
| Orange: "received and will be stored in a few seconds" | The vote waits for the next block. |
| Red: "No vote found" | The receipt number is not correct. |

## 10. Monitor the election

Open the election in the admin panel. The pages refresh every 3 seconds.

### 10.1 Summary tab

The **Summary** tab shows these values:

- The number of persons on the voter list.
- The number of persons who voted.
- The number of votes in blocks, and the number of votes that wait.
- The number of blocks.
- The number of checking computers that work.
- The number of voting codes that are in use now.

### 10.2 Vote records tab

1. Go to the **Vote records** tab.
2. Click **Check everything is safe**.
3. Make sure that the result is **Everything is safe**.

The check does these tests:

- Each block links to the block before it, and no block has changes.
- At least 3 checking computers signed each block.
- Each stored vote is complete.
- The votes in blocks plus the votes that wait equal the number of persons who voted.

> **NOTE:** The station saves the waiting votes into a new block every 10 seconds (the default time).

## 11. Test the checking computers

Use this procedure to show the fault tolerance of PBFT.

1. Open the election. Go to the **Checking computers** tab.
2. For one computer, click **Switched off** or **Cheating**.
3. Cast one or more votes. Refer to [section 8](#8-cast-a-vote-voter-procedure).
4. Click **Save waiting votes now**.
5. Make sure that the message shows **Saved as block N**.
6. Read **What happened in the last check**. The log shows each PBFT step.
7. Click **Working** to repair the computer.
8. Make sure that the computer has the same number of blocks as the other computers.

> **NOTE:** The station saves votes with one faulty computer. With two faulty computers, the
> station stops the save. The votes wait. They are not lost. Repair one computer to continue.

## 12. End the voting

If you set an end time, the station ends the voting at that time. To end the voting manually:

1. Open the election.
2. Click **End voting now**.
3. Read the message. Click **End voting**.
4. Make sure that the status changes to **Ended**.

> **NOTE:** Before the voting ends, the station saves all waiting votes. This needs at least
> 3 working checking computers.

## 13. Declare the result

1. Open the election.
2. Go to the **Result** tab.
3. Click **Declare result**.
4. Read the message. Click **Declare**.
5. Make sure that the result shows.

> **CAUTION:** You cannot cancel this action. After you declare the result, all voters can see it
> in the voter booth.

## 14. Delete an election

You can delete an election only before the voting starts.

1. Open the election.
2. Click **Delete this election**.
3. Read the message. Click **Delete**.

> **CAUTION:** You cannot cancel this action. The station deletes all files of the election.

## 15. Troubleshooting

| Problem | Possible cause | Action |
|---------|----------------|--------|
| The station does not start. The message says that `index.html` is missing. | The web panels are not built. | Run `make build`. Then run `make run`. |
| The station does not start. The message names an election. | The data of this election has damage. | Restore the `data` folder from a backup. |
| "Wrong username or password." | The login is not correct. | Type `admin` and `admin1234`. |
| "No match." | The voter ID or the name is not the same as on the voter list. | Make sure that the voter types the values exactly as on the list. |
| "you already have a voting code" | The voter got a code and did not use it. | Wait until the code stops (120 seconds by default). Then try again. |
| "wrong voting code, or it has run out of time" | The code is not correct, or the time ended. | Get a new code. Do [section 8](#8-cast-a-vote-voter-procedure) again from step 3. |
| "too many wrong voting codes; voting is locked" | Persons typed 5 wrong codes in 60 seconds. | Wait 60 seconds. The admin panel shows the time that remains. |
| "this booth is busy" | 20 voting codes are in use at the same time. | Wait one minute. Then try again. |
| "cannot end voting yet" | Fewer than 3 checking computers work. | Repair the computers. Refer to [section 11](#11-test-the-checking-computers). Then try again. |
| The status shows **Ending**. | The end time passed, but votes still wait. | Repair the checking computers. The station then ends the voting automatically. |

## 16. Remove all election data

> **WARNING:** This procedure deletes all elections and all votes permanently. Make a backup first if you need the data.

1. Stop the station. Refer to [section 3.2](#32-stop-the-station).
2. Delete the `data` folder in the root folder of the project.
3. Start the station. Refer to [section 3.1](#31-start-the-station).
