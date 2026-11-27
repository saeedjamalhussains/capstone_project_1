# TSBTChain, EVM and VVPAT: Basis and Roadmap

This document uses the rules of ASD-STE100 Simplified Technical English. Some technical names do
not follow the STE dictionary.

This document has three parts:

1. The EVM and VVPAT system of the Election Commission of India (ECI).
2. How TSBTChain uses the same principles.
3. The roadmap that moves TSBTChain nearer to real use with the ECI method.

> **NOTE:** TSBTChain is a student research project. It is not approved by the ECI.
> It does not replace the EVM. It examines how blockchain methods can add to the EVM principles.

---

## 1. The ECI system

### 1.1 The EVM

The ECI uses Electronic Voting Machines (EVMs) for elections in India. Bharat Electronics Limited
(BEL) and Electronics Corporation of India Limited (ECIL) make them.

An EVM has two units:

| Unit | Function |
|------|----------|
| Ballot Unit (BU) | The voter pushes the blue button next to the name and symbol of a candidate. |
| Control Unit (CU) | The presiding officer uses it. The officer pushes the **Ballot** button to let one voter cast one vote. The CU keeps the count of votes. |

Important properties of the EVM:

- The EVM is a standalone machine. It has no network connection.
- It operates on a battery. It does not need mains power.
- Its software is in a one-time programmable chip. Nobody can change it after manufacture.
- A NOTA ("None of the Above") button is on each ballot unit.

### 1.2 The VVPAT

The Voter Verifiable Paper Audit Trail (VVPAT) is a printer that connects to the EVM.

1. The voter pushes a button on the ballot unit.
2. The VVPAT prints a paper slip. The slip shows the serial number, the name and the symbol of the candidate.
3. The slip is visible to the voter through a glass window for 7 seconds.
4. The slip then falls into a sealed box. The voter cannot take it.

The paper slips let officials audit the electronic count. The ECI first used VVPATs in 2013.
Since the 2019 general election, all polling stations use VVPATs.

### 1.3 Procedures around the machines

- **Voter identification:** A polling officer finds the voter on the electoral roll. The officer puts indelible ink on a finger of the voter.
- **Mock poll:** Before the poll starts, officials cast test votes in front of the polling agents. Then they clear these votes.
- **Sealing:** Officials seal the machines after the poll. They keep them in guarded strong rooms until counting.
- **VVPAT audit:** At counting, officials count the paper slips of 5 random polling stations in each assembly segment. They compare them with the EVM count.
- **Burnt memory check:** In 2024 the Supreme Court allowed a further check. The candidates in second and third place can ask engineers to check the memory of 5% of the EVMs.

---

## 2. How TSBTChain uses the same principles

TSBTChain follows the EVM principles. Each principle has a digital equivalent.

| ECI principle | ECI method | TSBTChain method |
|---------------|------------|------------------|
| One person, one vote | Polling officer checks the roll. Indelible ink marks the voter. | Dynamic Election Identity (DEI). The same voter always gets the same DEI in one election. The station refuses a second vote. |
| One vote for each authorisation | The presiding officer pushes **Ballot** on the CU for each voter. | The station gives a 7-digit voting code (TSBT). The code permits exactly one vote. The station deletes it when the vote is cast. |
| Authorisation cannot move to a different person | The Ballot button works only on the machine in the booth. | The voting code is bound to the DEI of one voter. It cannot be transferred. |
| Short time to vote | The officer enables the ballot only when the voter is in the booth. | The voting code stops after a fixed time. The default is 120 seconds. |
| Secret ballot | The CU stores counts, not the identity of the voter. | Votes are encrypted. Stored votes have no link to the DEI. Ballots in a block are in random order. |
| Machine works offline | The EVM has no network. | The final system will run on offline units with cable connections only. |
| Paper audit trail | The VVPAT slip shows the vote to the voter. | The voter gets a receipt number. The voter can check that the vote is in a block. |
| Tamper evidence | Seals, strong rooms and a one-time programmable chip. | Each block links to the block before it. Four nodes sign each block. The station checks all signatures at each start. |
| Audit at counting | VVPAT slip count and burnt memory check. | The **Check everything is safe** function checks all blocks, signatures and vote counts. |

### 2.1 What TSBTChain adds

1. **No single point of failure.** One CU keeps the count in an EVM. In TSBTChain, four nodes keep a copy of the chain. The system continues if one node stops or cheats.
2. **Mathematical tamper evidence.** A change to one stored vote breaks the hash links. The audit finds it immediately.
3. **Verification by the voter after the poll.** The voter uses the receipt to find the vote in the chain. The receipt does not show the choice. Thus, the voter cannot use it to sell the vote.
4. **Automatic duplicate control.** The DEI and the voting code stop double votes without manual work.
5. **Full audit in seconds.** The station checks the full chain at each start and on request.

### 2.2 Gaps between TSBTChain and the ECI system

| Gap | ECI system | TSBTChain now |
|-----|------------|---------------|
| Paper record | A paper slip for each vote. | No paper record. |
| Choice verification by the voter | The voter sees the slip with the candidate. | The receipt shows only that the vote is stored. |
| Candidate symbols | Name, symbol and photo. | Name only. |
| NOTA | NOTA is on each ballot unit. | No NOTA option. |
| Published results | Per-candidate totals are published. | Only the winner and the margin are shown. |
| Voter identification | Photo identity card and the roll. | Voter ID and name only. |
| Hardware | Certified, standalone machines. | Software on a general-purpose computer. |
| Mock poll | Mandatory before each poll. | No mock poll mode. |
| Accessibility | Braille on the ballot unit. | No audio or Braille support. |

---

## 3. Roadmap

The roadmap has four phases. Each phase moves TSBTChain nearer to the ECI method.

### Phase 1: Match the ballot (software only)

| Item | Action | Result |
|------|--------|--------|
| 1.1 | Add NOTA as a fixed last option in each election. | Same choices as on an EVM ballot unit. |
| 1.2 | Add a symbol and a photo for each candidate. | Voters who cannot read can find their candidate. |
| 1.3 | Add an option to publish per-candidate totals. | Results in the same form as ECI results. |
| 1.4 | Add a mock poll mode. Officials cast test votes, see them counted, and then clear them before the real poll. | Same confidence check as the ECI mock poll. |
| 1.5 | Add audio output and large text to the voter booth. | Better access for voters with a visual disability. |

### Phase 2: Add a paper trail (VVPAT equivalent)

| Item | Action | Result |
|------|--------|--------|
| 2.1 | Connect a thermal printer behind a glass window. Print the candidate and a short code for 7 seconds. Then drop the slip into a sealed box. | Each vote has a paper record, as with VVPAT. |
| 2.2 | Print the receipt number on the slip. | Each paper slip links to one encrypted vote in the chain. |
| 2.3 | Add a function that compares a counted set of slips with the chain. | Officials can do the VVPAT audit against the blockchain. |
| 2.4 | Add a risk-limiting audit. The station selects the slips to count with a public random seed. | Fewer slips give a known level of confidence. |

### Phase 3: Strengthen identity and procedure

| Item | Action | Result |
|------|--------|--------|
| 3.1 | Add fingerprint and iris checks to the voter verification. | Same strength as a physical check by the polling officer. |
| 3.2 | Replace the fixed admin password with officer accounts. Each officer has a hardware key. | Each admin action has a known person. |
| 3.3 | Record each admin action in a signed log. | The same accountability as the presiding officer's diary. |
| 3.4 | Give the voting code on a paper token or smart card at the officer's desk. | The officer controls the authorisation, as with the **Ballot** button. |

### Phase 4: Dedicated offline hardware

| Item | Action | Result |
|------|--------|--------|
| 4.1 | Put each PBFT node into a separate sealed unit. | Each node is a physical machine, as each EVM is. |
| 4.2 | Connect the units only with cables. Remove all wireless parts. | No remote attack path. |
| 4.3 | Use a battery supply in each unit. | Operation without mains power, as with the EVM. |
| 4.4 | Store the software in read-only memory. Sign each release. | Same protection as the one-time programmable chip. |
| 4.5 | Request an independent security audit and a certification test. | Evidence for review by the election authority. |

---

## 4. References

1. Election Commission of India. *Manual on Electronic Voting Machine and VVPAT*. Refer to the current edition on <https://eci.gov.in>.
2. Supreme Court of India. *Association for Democratic Reforms v. Election Commission of India*, judgment of April 2024.
3. Weyl, E. G., Ohlhaver, P., and Buterin, V. (2022). *Decentralized Society: Finding Web3's Soul*. SSRN 4105763.
4. Castro, M., and Liskov, B. (1999). *Practical Byzantine Fault Tolerance*. OSDI '99, pp. 173–186.
